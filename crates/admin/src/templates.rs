//! Email templates: list, read every version, preview, publish a new version.
//!
//! Versions are never changed or removed (a database trigger refuses it), so
//! each email sent can be traced to the exact text it used. Going back to an
//! older text means publishing it again as a new version. New emails always
//! use the newest version for their language.

use std::collections::HashMap;

use identity::email::{SITE_NAME_PLACEHOLDER, placeholders, render, used_placeholders};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, Postgres, Row as _, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;

use crate::RequestMeta;
use crate::access::{AdminPermission, PlatformAccess};
use crate::audit::{self, Actor};
use crate::error::AdminError;

pub const SUBJECT_MAX: usize = 200;
pub const BODY_MAX: usize = 20_000;
/// The most versions [`get`] returns.
pub const HISTORY_LIMIT: i64 = 50;

/// The newest version of one template in one language.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct TemplateSummary {
    pub key: String,
    pub locale: String,
    pub version: i32,
    pub subject: String,
    #[serde(with = "time::serde::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    pub published_at: OffsetDateTime,
}

/// One published version.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct TemplateVersion {
    pub version: i32,
    pub subject: String,
    pub body_text: String,
    pub body_html: String,
    #[serde(with = "time::serde::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    pub published_at: OffsetDateTime,
    /// Who published it; empty for versions that came with the software.
    pub published_by_name: Option<String>,
}

/// A template in one language with its history, newest first.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct TemplateDetail {
    pub key: String,
    pub locale: String,
    /// Placeholders this template may use, like `link` for `{{link}}`.
    pub placeholders: Vec<String>,
    pub versions: Vec<TemplateVersion>,
}

/// A new text for a template.
#[derive(Clone, Debug, Deserialize, ToSchema)]
pub struct TemplateDraft {
    pub subject: String,
    pub body_text: String,
    pub body_html: String,
}

/// A draft with example values filled in.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct TemplatePreview {
    pub subject: String,
    pub body_text: String,
    pub body_html: String,
}

/// The newest version of every template, by name and language.
///
/// # Errors
/// `Forbidden` without `admin.settings.read`; database errors.
pub async fn list(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<Vec<TemplateSummary>, AdminError> {
    access.require(AdminPermission::SettingsRead)?;
    let rows = sqlx::query(
        "SELECT DISTINCT ON (key, locale) key, locale, version, subject, published_at
           FROM email_templates ORDER BY key, locale, version DESC",
    )
    .fetch_all(conn)
    .await?;
    rows.iter()
        .map(|r| {
            Ok(TemplateSummary {
                key: r.try_get("key")?,
                locale: r.try_get("locale")?,
                version: r.try_get("version")?,
                subject: r.try_get("subject")?,
                published_at: r.try_get("published_at")?,
            })
        })
        .collect::<Result<_, sqlx::Error>>()
        .map_err(AdminError::from)
}

fn allowed_placeholders(key: &str) -> Option<Vec<String>> {
    placeholders(key).map(|p| {
        p.iter()
            .copied()
            .chain([SITE_NAME_PLACEHOLDER])
            .map(str::to_owned)
            .collect()
    })
}

/// One template in one language with its versions, newest first.
///
/// # Errors
/// `Forbidden`; `NotFound` for an unknown template or language; database errors.
pub async fn get(
    conn: &mut PgConnection,
    access: &PlatformAccess,
    key: &str,
    locale: &str,
) -> Result<TemplateDetail, AdminError> {
    access.require(AdminPermission::SettingsRead)?;
    let allowed = allowed_placeholders(key).ok_or(AdminError::NotFound)?;
    let rows = sqlx::query(
        "SELECT t.version, t.subject, t.body_text, t.body_html, t.published_at,
                u.display_name AS published_by_name
           FROM email_templates t LEFT JOIN users u ON u.id = t.published_by
          WHERE t.key = $1 AND t.locale = $2
          ORDER BY t.version DESC LIMIT $3",
    )
    .bind(key)
    .bind(locale)
    .bind(HISTORY_LIMIT)
    .fetch_all(conn)
    .await?;
    if rows.is_empty() {
        return Err(AdminError::NotFound);
    }
    let versions = rows
        .iter()
        .map(|r| {
            Ok(TemplateVersion {
                version: r.try_get("version")?,
                subject: r.try_get("subject")?,
                body_text: r.try_get("body_text")?,
                body_html: r.try_get("body_html")?,
                published_at: r.try_get("published_at")?,
                published_by_name: r.try_get("published_by_name")?,
            })
        })
        .collect::<Result<_, sqlx::Error>>()?;
    Ok(TemplateDetail {
        key: key.to_owned(),
        locale: locale.to_owned(),
        placeholders: allowed,
        versions,
    })
}

fn field_error(field: &'static str, code: &'static str) -> AdminError {
    AdminError::Validation { field, code }
}

/// Checks a draft for template `key`.
///
/// # Errors
/// `NotFound` for an unknown template; `Validation` naming the field:
/// `invalid` (empty, too long, or a line break in the subject),
/// `unknown_placeholder`, `missing_link` (a body without `{{link}}`), or
/// `missing_code` (a sign-in code body without `{{code}}`).
pub fn validate(key: &str, draft: &TemplateDraft) -> Result<(), AdminError> {
    let allowed = allowed_placeholders(key).ok_or(AdminError::NotFound)?;
    let subject = draft.subject.trim();
    if subject.is_empty()
        || subject.chars().count() > SUBJECT_MAX
        || subject.chars().any(char::is_control)
    {
        return Err(field_error("subject", "invalid"));
    }
    let fields: [(&'static str, &str); 3] = [
        ("subject", &draft.subject),
        ("body_text", &draft.body_text),
        ("body_html", &draft.body_html),
    ];
    for (field, text) in fields {
        if field != "subject" && (text.trim().is_empty() || text.len() > BODY_MAX) {
            return Err(field_error(field, "invalid"));
        }
        let used = used_placeholders(text);
        if used.iter().any(|p| !allowed.contains(p)) {
            return Err(field_error(field, "unknown_placeholder"));
        }
        let required = identity::email::required_placeholder(key);
        if field != "subject" && !used.iter().any(|p| p == required) {
            let code = if required == "code" {
                "missing_code"
            } else {
                "missing_link"
            };
            return Err(field_error(field, code));
        }
    }
    Ok(())
}

/// Example values for previews.
fn sample_values(site_name: &str) -> HashMap<String, String> {
    [
        ("display_name", "Rahima Akter"),
        ("link", "https://example.com/link"),
        ("expires_minutes", "30"),
        ("expires_days", "7"),
        ("inviter_name", "Rahima Akter"),
        ("tenant_name", "Example Ltd"),
        ("alert_text", "5 runs failed in the last hour (limit 3)."),
        ("code", "482913"),
        (SITE_NAME_PLACEHOLDER, site_name),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect()
}

/// Renders a draft with example values, exactly as the email worker would.
///
/// # Errors
/// As [`validate`].
pub fn preview(
    key: &str,
    draft: &TemplateDraft,
    site_name: &str,
) -> Result<TemplatePreview, AdminError> {
    validate(key, draft)?;
    let values = sample_values(site_name);
    Ok(TemplatePreview {
        subject: render(draft.subject.trim(), &values, false),
        body_text: render(&draft.body_text, &values, false),
        body_html: render(&draft.body_html, &values, true),
    })
}

/// Publishes a draft as the next version; new emails use it at once.
/// `based_on` is the version the editor started from: if someone published
/// in between, nothing is saved (`Conflict("template_changed")`).
/// Needs `admin.settings.manage`.
///
/// # Errors
/// `Forbidden`; `NotFound`; `Validation`; `Conflict`; database errors.
pub async fn publish(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    key: &str,
    locale: &str,
    based_on: i32,
    draft: &TemplateDraft,
    meta: &RequestMeta,
) -> Result<i32, AdminError> {
    access.require(AdminPermission::SettingsManage)?;
    validate(key, draft)?;
    // Serializes publishing of this template, so two staff can't both
    // publish "the next version" at once.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('email_templates:' || $1 || ':' || $2))")
        .bind(key)
        .bind(locale)
        .execute(&mut **tx)
        .await?;
    let latest: Option<i32> = sqlx::query_scalar(
        "SELECT max(version) FROM email_templates WHERE key = $1 AND locale = $2",
    )
    .bind(key)
    .bind(locale)
    .fetch_one(&mut **tx)
    .await?;
    let latest = latest.ok_or(AdminError::NotFound)?;
    if latest != based_on {
        return Err(AdminError::Conflict("template_changed"));
    }
    let version = latest + 1;
    sqlx::query(
        "INSERT INTO email_templates
             (key, locale, version, subject, body_text, body_html, published_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(key)
    .bind(locale)
    .bind(version)
    .bind(draft.subject.trim())
    .bind(&draft.body_text)
    .bind(&draft.body_html)
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "email_template.published",
        ("email_template", &format!("{key}/{locale}")),
        json!({ "version": version, "previous": latest }),
        meta,
    )
    .await?;
    Ok(version)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(subject: &str, text: &str, html: &str) -> TemplateDraft {
        TemplateDraft {
            subject: subject.into(),
            body_text: text.into(),
            body_html: html.into(),
        }
    }

    fn code(err: Result<(), AdminError>) -> Option<(&'static str, &'static str)> {
        match err {
            Err(AdminError::Validation { field, code }) => Some((field, code)),
            _ => None,
        }
    }

    #[test]
    fn a_good_draft_passes() {
        let d = draft(
            "Welcome to {{site_name}}",
            "Hi {{display_name}}: {{link}}",
            "<p>{{link}}</p>",
        );
        assert!(validate("verify_email", &d).is_ok());
    }

    #[test]
    fn rejects_unknown_placeholders_missing_links_and_bad_subjects() {
        let ok_text = "{{link}}";
        assert_eq!(
            code(validate(
                "verify_email",
                &draft("{{tenant_name}}", ok_text, ok_text)
            )),
            Some(("subject", "unknown_placeholder"))
        );
        assert_eq!(
            code(validate("verify_email", &draft("S", "no link", ok_text))),
            Some(("body_text", "missing_link"))
        );
        assert_eq!(
            code(validate(
                "verify_email",
                &draft("S", ok_text, "<p>{{password}}</p>{{link}}")
            )),
            Some(("body_html", "unknown_placeholder"))
        );
        assert_eq!(
            code(validate("verify_email", &draft("a\nb", ok_text, ok_text))),
            Some(("subject", "invalid"))
        );
        assert_eq!(
            code(validate("verify_email", &draft("S", ok_text, " "))),
            Some(("body_html", "invalid"))
        );
        assert!(matches!(
            validate("nope", &draft("S", ok_text, ok_text)),
            Err(AdminError::NotFound)
        ));
    }

    #[test]
    fn previews_escape_html_values_only() {
        let p = preview(
            "invitation",
            &draft(
                "{{tenant_name}} & you",
                "{{link}}",
                "<a href=\"{{link}}\">{{site_name}}</a>",
            ),
            "A<b>",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(p.subject, "Example Ltd & you");
        assert_eq!(
            p.body_html,
            "<a href=\"https://example.com/link\">A&lt;b&gt;</a>"
        );
    }
}
