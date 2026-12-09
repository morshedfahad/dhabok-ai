//! Authentication emails: template rendering and the durable outbox (ADR-005, ADR-006).
//!
//! Mail is written to `system_email_outbox` in the same transaction as the
//! change that caused it. A worker claims due rows with `FOR UPDATE SKIP
//! LOCKED`, takes a lease, sends and records the outcome. Failed sends are
//! retried with backoff up to `max_attempts`. Delivery is at-least-once: a
//! crash between sending and recording can repeat a mail, never lose one.

use std::collections::HashMap;

use infrastructure::mail::{MailSender, OutgoingMail};
use serde_json::Value;
use sqlx::{PgConnection, PgPool, Row as _};
use uuid::Uuid;

/// Template keys used by the identity flows.
pub mod templates {
    pub const VERIFY_EMAIL: &str = "verify_email";
    pub const RESET_PASSWORD: &str = "reset_password";
    pub const ACCOUNT_EXISTS: &str = "account_exists";
    pub const PASSWORD_CHANGED: &str = "password_changed";
    /// A one-time sign-in code (no link: the code is the point).
    pub const SIGN_IN_CODE: &str = "sign_in_code";
    /// Sent by the tenancy module.
    pub const INVITATION: &str = "invitation";
    /// Sent by the monitoring alerts (database function `fire_alerts`).
    pub const ALERT: &str = "alert";
    /// Sent by the platform alerts (database function `fire_platform_alerts`).
    pub const PLATFORM_ALERT: &str = "platform_alert";
}

/// Filled in for every email: the site name from the admin settings.
pub const SITE_NAME_PLACEHOLDER: &str = "site_name";

/// The placeholders each template may use, besides [`SITE_NAME_PLACEHOLDER`].
/// `None` for an unknown template. Every template has a required
/// placeholder (see [`required_placeholder`]) that must stay in both bodies,
/// or the email would be useless.
#[must_use]
pub fn placeholders(template_key: &str) -> Option<&'static [&'static str]> {
    use templates::{
        ACCOUNT_EXISTS, ALERT, INVITATION, PASSWORD_CHANGED, PLATFORM_ALERT, RESET_PASSWORD,
        SIGN_IN_CODE, VERIFY_EMAIL,
    };
    match template_key {
        VERIFY_EMAIL | RESET_PASSWORD => Some(&["display_name", "link", "expires_minutes"]),
        ACCOUNT_EXISTS | PASSWORD_CHANGED => Some(&["display_name", "link"]),
        INVITATION => Some(&["inviter_name", "tenant_name", "link", "expires_days"]),
        ALERT => Some(&["tenant_name", "alert_text", "link"]),
        PLATFORM_ALERT => Some(&["alert_text", "link"]),
        SIGN_IN_CODE => Some(&["code", "expires_minutes"]),
        _ => None,
    }
}

/// The placeholder both bodies must keep: `code` for the sign-in code,
/// `link` for every other email.
#[must_use]
pub fn required_placeholder(template_key: &str) -> &'static str {
    if template_key == templates::SIGN_IN_CODE {
        "code"
    } else {
        "link"
    }
}

/// The placeholder names used in `template`, in order of first use.
#[must_use]
pub fn used_placeholders(template: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else { break };
        let key = after[..end].trim().to_owned();
        if !out.contains(&key) {
            out.push(key);
        }
        rest = &after[end + 2..];
    }
    out
}

/// Replaces `{{name}}` placeholders. With `escape_html`, every value is
/// HTML-escaped, so user-controlled values (display names) can't inject markup.
/// Unknown placeholders render as empty text.
#[must_use]
pub fn render(template: &str, values: &HashMap<String, String>, escape_html: bool) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            out.push_str(&rest[start..]);
            return out;
        };
        let key = after[..end].trim();
        let value = values.get(key).map(String::as_str).unwrap_or_default();
        if escape_html {
            out.push_str(&html_escape(value));
        } else {
            out.push_str(value);
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    out
}

fn html_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// Queues an email inside the caller's transaction, using the latest
/// published version of the template for the locale.
///
/// # Errors
/// Returns a database error, including when the template doesn't exist.
pub async fn enqueue_system(
    conn: &mut PgConnection,
    user_id: Option<Uuid>,
    template_key: &str,
    locale: &str,
    to_email: &str,
    payload: Value,
) -> Result<Uuid, sqlx::Error> {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO system_email_outbox
             (id, user_id, template_key, template_version, locale, to_email, payload)
         SELECT $1, $2, $3, max(version), $4, $5, $6
         FROM email_templates WHERE key = $3 AND locale = $4
         HAVING max(version) IS NOT NULL",
    )
    .bind(id)
    .bind(user_id)
    .bind(template_key)
    .bind(locale)
    .bind(to_email)
    .bind(payload)
    .execute(&mut *conn)
    .await
    .and_then(|r| {
        if r.rows_affected() == 1 {
            Ok(id)
        } else {
            Err(sqlx::Error::RowNotFound)
        }
    })
}

/// Result of one worker pass.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PassReport {
    pub sent: usize,
    pub retried: usize,
    pub failed: usize,
}

/// Claims up to `batch` due emails, sends them and records the outcome.
///
/// # Errors
/// Returns a database error. Send failures are recorded, not returned.
pub async fn process_due(
    pool: &PgPool,
    mailer: &dyn MailSender,
    batch: i64,
) -> Result<PassReport, sqlx::Error> {
    // Claim: pending rows that are due, plus rows whose lease ran out
    // (a worker crashed mid-send).
    let rows = sqlx::query(
        "UPDATE system_email_outbox o
            SET status = 'sending', attempts = o.attempts + 1,
                lease_expires_at = now() + interval '2 minutes'
          WHERE o.id IN (
                SELECT id FROM system_email_outbox
                 WHERE (status = 'pending' AND next_attempt_at <= now())
                    OR (status = 'sending' AND lease_expires_at < now())
                 ORDER BY next_attempt_at
                 LIMIT $1
                 FOR UPDATE SKIP LOCKED)
      RETURNING o.id, o.template_key, o.template_version, o.locale, o.to_email::text AS to_email,
                o.payload, o.attempts, o.max_attempts",
    )
    .bind(batch)
    .fetch_all(pool)
    .await?;

    let mut report = PassReport::default();
    if rows.is_empty() {
        return Ok(report);
    }
    let site_name = match settings::site(pool).await {
        Ok(site) => site.name,
        Err(err) => {
            tracing::warn!(error = %err, "could not read the site settings; using the default name");
            settings::DEFAULT_SITE_NAME.to_owned()
        }
    };
    for row in rows {
        let id: Uuid = row.try_get("id")?;
        let attempts: i32 = row.try_get("attempts")?;
        let max_attempts: i32 = row.try_get("max_attempts")?;
        let outcome = send_one(pool, mailer, &row, &site_name).await;
        match outcome {
            Ok(()) => {
                sqlx::query(
                    "UPDATE system_email_outbox
                        SET status = 'sent', sent_at = now(), lease_expires_at = NULL,
                            payload = '{}'::jsonb, last_error = NULL
                      WHERE id = $1",
                )
                .bind(id)
                .execute(pool)
                .await?;
                report.sent += 1;
            }
            Err(reason) => {
                let give_up = attempts >= max_attempts;
                tracing::warn!(email_id = %id, attempts, give_up, %reason, "email send failed");
                sqlx::query(
                    "UPDATE system_email_outbox
                        SET status = CASE WHEN $2 THEN 'failed' ELSE 'pending' END,
                            lease_expires_at = NULL,
                            last_error = $3,
                            next_attempt_at = now() + make_interval(secs => LEAST(3600, 10 * power(2, $4)))
                      WHERE id = $1",
                )
                .bind(id)
                .bind(give_up)
                .bind(reason)
                .bind(f64::from(attempts))
                .execute(pool)
                .await?;
                if give_up {
                    report.failed += 1;
                } else {
                    report.retried += 1;
                }
            }
        }
    }
    Ok(report)
}

async fn send_one(
    pool: &PgPool,
    mailer: &dyn MailSender,
    row: &sqlx::postgres::PgRow,
    site_name: &str,
) -> Result<(), String> {
    let key: String = row.try_get("template_key").map_err(|_| "bad row")?;
    let version: i32 = row.try_get("template_version").map_err(|_| "bad row")?;
    let locale: String = row.try_get("locale").map_err(|_| "bad row")?;
    let to: String = row.try_get("to_email").map_err(|_| "bad row")?;
    let payload: Value = row.try_get("payload").map_err(|_| "bad row")?;

    let template = sqlx::query(
        "SELECT subject, body_text, body_html FROM email_templates
          WHERE key = $1 AND locale = $2 AND version = $3",
    )
    .bind(&key)
    .bind(&locale)
    .bind(version)
    .fetch_one(pool)
    .await
    .map_err(|_| "template missing".to_owned())?;

    let mut values: HashMap<String, String> = payload
        .as_object()
        .map(|m| {
            m.iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        v.as_str().map_or_else(|| v.to_string(), str::to_owned),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    values
        .entry(SITE_NAME_PLACEHOLDER.to_owned())
        .or_insert_with(|| site_name.to_owned());
    let subject: String = template.try_get("subject").map_err(|_| "bad template")?;
    let text: String = template.try_get("body_text").map_err(|_| "bad template")?;
    let html: String = template.try_get("body_html").map_err(|_| "bad template")?;

    mailer
        .send(OutgoingMail {
            to,
            subject: render(&subject, &values, false),
            text_body: render(&text, &values, false),
            html_body: Some(render(&html, &values, true)),
        })
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn placeholders_are_replaced() {
        let v = values(&[("display_name", "Rahim"), ("link", "https://x/y?t=1")]);
        assert_eq!(
            render("Hi {{display_name}}, open {{ link }}.", &v, false),
            "Hi Rahim, open https://x/y?t=1."
        );
    }

    #[test]
    fn html_values_are_escaped() {
        let v = values(&[("display_name", "<script>alert(1)</script>\"&'")]);
        let out = render("<p>{{display_name}}</p>", &v, true);
        assert_eq!(
            out,
            "<p>&lt;script&gt;alert(1)&lt;/script&gt;&quot;&amp;&#39;</p>"
        );
    }

    #[test]
    fn lists_used_placeholders_once_in_order() {
        assert_eq!(
            used_placeholders("{{ link }} {{site_name}} {{link}} {{open"),
            vec!["link".to_owned(), "site_name".to_owned()]
        );
    }

    #[test]
    fn every_template_has_a_link() {
        for key in [
            templates::VERIFY_EMAIL,
            templates::RESET_PASSWORD,
            templates::ACCOUNT_EXISTS,
            templates::PASSWORD_CHANGED,
            templates::INVITATION,
        ] {
            assert!(
                placeholders(key).is_some_and(|p| p.contains(&"link")),
                "{key}"
            );
        }
        assert_eq!(placeholders("nope"), None);
    }

    #[test]
    fn unknown_and_unclosed_placeholders_are_safe() {
        let v = values(&[]);
        assert_eq!(render("a {{missing}} b", &v, true), "a  b");
        assert_eq!(render("a {{open", &v, true), "a {{open");
    }
}
