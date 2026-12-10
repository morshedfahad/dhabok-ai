//! Help for Dhabok's own users: questions and answers by language, the
//! support chat box (a chat box key from the platform's own organization)
//! and a contact address, all edited by staff; and the contact form's
//! messages, which staff mark handled. Changes are audited.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, Postgres, Row as _, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::RequestMeta;
use crate::access::{AdminPermission, PlatformAccess};
use crate::audit::{self, Actor};
use crate::error::AdminError;

const SETTING: &str = "help";
/// The most questions.
pub const FAQ_MAX: usize = 40;

/// One question and its answer, by language code (`en`, `bn-BD`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct FaqItem {
    pub question: BTreeMap<String, String>,
    pub answer: BTreeMap<String, String>,
}

/// The help page's content.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct HelpSettings {
    pub faq: Vec<FaqItem>,
    /// A chat box key (Customer chat in the platform's own organization);
    /// `None`: no chat on the help page.
    pub chat_key: Option<String>,
    /// Shown on the help page; `None`: not shown.
    pub contact_email: Option<String>,
}

fn qa(q_en: &str, a_en: &str, q_bn: &str, a_bn: &str) -> FaqItem {
    FaqItem {
        question: BTreeMap::from([("en".into(), q_en.into()), ("bn-BD".into(), q_bn.into())]),
        answer: BTreeMap::from([("en".into(), a_en.into()), ("bn-BD".into(), a_bn.into())]),
    }
}

impl Default for HelpSettings {
    fn default() -> Self {
        Self {
            faq: vec![
                qa(
                    "What is Dhabok?",
                    "Dhabok gives your business an AI team. You describe a goal in plain words; the AI CEO plans it, picks team members (agents) and runs the steps, asking you before anything important.",
                    "ধাবক কী?",
                    "ধাবক আপনার ব্যবসাকে একটি AI টিম দেয়। আপনি সহজ ভাষায় একটি লক্ষ্য লিখবেন; AI CEO পরিকল্পনা করে, টিম সদস্য (এজেন্ট) বেছে নেয় এবং ধাপগুলো চালায়, গুরুত্বপূর্ণ কিছুর আগে আপনাকে জিজ্ঞেস করে।",
                ),
                qa(
                    "How do I start?",
                    "Create an organization, then open Goals and write what you want done. Review the plan the AI CEO suggests and confirm it.",
                    "কীভাবে শুরু করব?",
                    "একটি প্রতিষ্ঠান তৈরি করুন, তারপর লক্ষ্য-তে গিয়ে কী করাতে চান লিখুন। AI CEO যে পরিকল্পনা দেয় তা দেখে নিশ্চিত করুন।",
                ),
                qa(
                    "What are credits?",
                    "Credits pay for the AI's work. Every answer and step uses some. See your balance and history under Credits, and buy more there.",
                    "ক্রেডিট কী?",
                    "ক্রেডিট দিয়ে AI-এর কাজের খরচ মেটানো হয়। প্রতিটি উত্তর ও ধাপে কিছু ক্রেডিট লাগে। ক্রেডিট পাতায় ব্যালান্স ও ইতিহাস দেখুন এবং সেখান থেকে আরও কিনুন।",
                ),
                qa(
                    "How do I control spending?",
                    "Give a goal a budget, and give each team member a monthly limit. You get an email at 80%; at 100% its work waits until you raise the limit.",
                    "খরচ কীভাবে নিয়ন্ত্রণ করব?",
                    "প্রতিটি লক্ষ্যের জন্য বাজেট দিন, আর প্রতিটি টিম সদস্যের জন্য মাসিক সীমা দিন। ৮০%-এ আপনি ইমেইল পাবেন; ১০০%-এ সীমা বাড়ানো পর্যন্ত কাজ অপেক্ষায় থাকবে।",
                ),
                qa(
                    "Can the AI do things without asking me?",
                    "Only as much as you allow. Choose the autonomy level for each goal. Actions marked as needing approval, and adding new team members, always wait for a person.",
                    "AI কি আমাকে না জিজ্ঞেস করে কাজ করতে পারে?",
                    "আপনি যতটুকু অনুমতি দেবেন ততটুকুই। প্রতিটি লক্ষ্যের জন্য স্বাধীনতার মাত্রা বেছে নিন। অনুমোদন লাগে এমন কাজ আর নতুন টিম সদস্য যোগ করা সবসময় একজন মানুষের অপেক্ষায় থাকে।",
                ),
                qa(
                    "Is my data private?",
                    "Yes. Each organization's data is kept apart from every other's, and your documents are used only for your own team.",
                    "আমার তথ্য কি গোপন থাকে?",
                    "হ্যাঁ। প্রতিটি প্রতিষ্ঠানের তথ্য অন্যদের থেকে আলাদা রাখা হয়, আর আপনার ডকুমেন্ট শুধু আপনার নিজের টিমের কাজে ব্যবহার হয়।",
                ),
                qa(
                    "How do I put a chat box on my website?",
                    "Open Agents, then Customer chat. Create a chat box, add your website's address, and paste the embed code on your site.",
                    "আমার ওয়েবসাইটে চ্যাট বক্স কীভাবে বসাব?",
                    "এজেন্ট, তারপর গ্রাহক চ্যাট-এ যান। একটি চ্যাট বক্স তৈরি করুন, আপনার ওয়েবসাইটের ঠিকানা দিন, আর এমবেড কোডটি আপনার সাইটে বসান।",
                ),
                qa(
                    "Can I use Dhabok in Bangla?",
                    "Yes. Switch the language at the top of any page. The AI answers in the language you write in.",
                    "ধাবক কি বাংলায় ব্যবহার করা যায়?",
                    "হ্যাঁ। যেকোনো পাতার ওপরে ভাষা বদলান। আপনি যে ভাষায় লিখবেন AI সেই ভাষায় উত্তর দেয়।",
                ),
            ],
            chat_key: None,
            contact_email: None,
        }
    }
}

fn invalid(field: &'static str) -> AdminError {
    AdminError::Validation {
        field,
        code: "invalid",
    }
}

/// A plain email check: one `@`, a dot after it, no spaces, at most 254.
#[must_use]
pub fn looks_like_email(e: &str) -> bool {
    let Some((user, domain)) = e.split_once('@') else {
        return false;
    };
    e.len() <= 254
        && !user.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains('@')
        && !e.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn check_text(map: &BTreeMap<String, String>, max: usize) -> bool {
    !map.is_empty()
        && map.len() <= 10
        && map.iter().all(|(k, v)| {
            !k.is_empty() && k.len() <= 10 && !v.trim().is_empty() && v.chars().count() <= max
        })
}

/// Checks help settings.
///
/// # Errors
/// `Validation` on `faq`, `chat_key` or `contact_email`.
pub fn check(input: &HelpSettings) -> Result<HelpSettings, AdminError> {
    if input.faq.len() > FAQ_MAX
        || !input
            .faq
            .iter()
            .all(|f| check_text(&f.question, 200) && check_text(&f.answer, 2000))
    {
        return Err(invalid("faq"));
    }
    let chat_key = input
        .chat_key
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(str::to_owned);
    if chat_key.as_deref().is_some_and(|k| {
        !(20..=64).contains(&k.len())
            || !k
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    }) {
        return Err(invalid("chat_key"));
    }
    let contact_email = input
        .contact_email
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .map(str::to_owned);
    if contact_email
        .as_deref()
        .is_some_and(|e| !looks_like_email(e))
    {
        return Err(invalid("contact_email"));
    }
    Ok(HelpSettings {
        faq: input
            .faq
            .iter()
            .map(|f| FaqItem {
                question: f
                    .question
                    .iter()
                    .map(|(k, v)| (k.clone(), v.trim().to_owned()))
                    .collect(),
                answer: f
                    .answer
                    .iter()
                    .map(|(k, v)| (k.clone(), v.trim().to_owned()))
                    .collect(),
            })
            .collect(),
        chat_key,
        contact_email,
    })
}

/// The help page's content (anyone; the app's database role may read it).
///
/// # Errors
/// Database errors.
pub async fn read(conn: &mut PgConnection) -> Result<HelpSettings, sqlx::Error> {
    let value: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM platform_settings WHERE key = $1")
            .bind(SETTING)
            .fetch_optional(conn)
            .await?;
    Ok(value
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default())
}

/// The help settings, for staff. Needs `admin.settings.read`.
///
/// # Errors
/// `Forbidden`; database errors.
pub async fn settings(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<HelpSettings, AdminError> {
    access.require(AdminPermission::SettingsRead)?;
    Ok(read(conn).await?)
}

/// Changes the help settings. Needs `admin.settings.manage`.
///
/// # Errors
/// `Forbidden`; `Validation`; database errors.
pub async fn update(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    input: &HelpSettings,
    meta: &RequestMeta,
) -> Result<HelpSettings, AdminError> {
    access.require(AdminPermission::SettingsManage)?;
    let checked = check(input)?;
    sqlx::query(
        "INSERT INTO platform_settings (key, value, updated_at, updated_by)
         VALUES ($1, $2, now(), $3)
         ON CONFLICT (key) DO UPDATE
            SET value = EXCLUDED.value, updated_at = now(), updated_by = EXCLUDED.updated_by",
    )
    .bind(SETTING)
    .bind(json!(checked))
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "settings.help.updated",
        ("settings", SETTING),
        json!({ "questions": checked.faq.len(), "chat": checked.chat_key.is_some() }),
        meta,
    )
    .await?;
    Ok(checked)
}

/// A message from the contact form.
#[derive(Clone, Debug, Deserialize, ToSchema)]
pub struct ContactInput {
    pub name: String,
    pub email: String,
    /// `account`, `billing`, `agents`, `bug`, `feedback` or `other`.
    pub topic: String,
    pub message: String,
}

/// Checks a contact message.
///
/// # Errors
/// `Validation` on `name`, `email`, `topic` or `message`.
pub fn check_contact(input: &ContactInput) -> Result<ContactInput, AdminError> {
    let name = input.name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(invalid("name"));
    }
    let email = input.email.trim();
    if !looks_like_email(email) {
        return Err(invalid("email"));
    }
    if !matches!(
        input.topic.as_str(),
        "account" | "billing" | "agents" | "bug" | "feedback" | "other"
    ) {
        return Err(invalid("topic"));
    }
    let message = input.message.trim();
    if message.is_empty() {
        return Err(AdminError::Validation {
            field: "message",
            code: "required",
        });
    }
    if message.chars().count() > 8000 {
        return Err(AdminError::Validation {
            field: "message",
            code: "too_long",
        });
    }
    Ok(ContactInput {
        name: name.to_owned(),
        email: email.to_owned(),
        topic: input.topic.clone(),
        message: message.to_owned(),
    })
}

/// Keeps a contact message for staff (the app's database role may only add).
///
/// # Errors
/// `Validation`; database errors.
pub async fn contact(
    conn: &mut PgConnection,
    user_id: Option<Uuid>,
    input: &ContactInput,
) -> Result<Uuid, AdminError> {
    let c = check_contact(input)?;
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO support_requests (id, user_id, name, email, topic, message)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(user_id)
    .bind(&c.name)
    .bind(&c.email)
    .bind(&c.topic)
    .bind(&c.message)
    .execute(conn)
    .await?;
    Ok(id)
}

/// A contact message as staff see it.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct SupportRequest {
    pub id: Uuid,
    pub user_id: Option<Uuid>,
    pub name: String,
    pub email: String,
    pub topic: String,
    pub message: String,
    /// `open` or `handled`.
    pub status: String,
    pub handled_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub handled_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// Contact messages, open first, newest first (up to 200). Needs
/// `admin.users.read` (they hold people's addresses).
///
/// # Errors
/// `Forbidden`; database errors.
pub async fn requests(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<Vec<SupportRequest>, AdminError> {
    access.require(AdminPermission::UsersRead)?;
    let rows = sqlx::query(
        "SELECT s.id, s.user_id, s.name, s.email, s.topic, s.message, s.status,
                u.display_name AS handled_by_name, s.handled_at, s.created_at
           FROM support_requests s LEFT JOIN users u ON u.id = s.handled_by
          ORDER BY (s.status = 'open') DESC, s.created_at DESC LIMIT 200",
    )
    .fetch_all(conn)
    .await?;
    rows.iter()
        .map(|r| {
            Ok(SupportRequest {
                id: r.try_get("id")?,
                user_id: r.try_get("user_id")?,
                name: r.try_get("name")?,
                email: r.try_get("email")?,
                topic: r.try_get("topic")?,
                message: r.try_get("message")?,
                status: r.try_get("status")?,
                handled_by_name: r.try_get("handled_by_name")?,
                handled_at: r.try_get("handled_at")?,
                created_at: r.try_get("created_at")?,
            })
        })
        .collect::<Result<_, sqlx::Error>>()
        .map_err(AdminError::from)
}

/// Marks a contact message handled (or open again). Needs `admin.users.read`.
///
/// # Errors
/// `Forbidden`; `NotFound`; database errors.
pub async fn set_handled(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    id: Uuid,
    handled: bool,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::UsersRead)?;
    let n = sqlx::query(
        "UPDATE support_requests
            SET status = CASE WHEN $2 THEN 'handled' ELSE 'open' END,
                handled_by = CASE WHEN $2 THEN $3 END,
                handled_at = CASE WHEN $2 THEN now() END
          WHERE id = $1",
    )
    .bind(id)
    .bind(handled)
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(AdminError::NotFound);
    }
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        if handled {
            "support_request.handled"
        } else {
            "support_request.reopened"
        },
        ("support_request", &id.to_string()),
        json!({}),
        meta,
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid_and_in_both_languages() {
        let d = HelpSettings::default();
        assert!(check(&d).is_ok());
        assert!(
            d.faq
                .iter()
                .all(|f| f.question.contains_key("bn-BD") && f.answer.contains_key("en"))
        );
    }

    #[test]
    fn settings_are_checked() {
        let mut s = HelpSettings {
            chat_key: Some(" short ".into()),
            ..HelpSettings::default()
        };
        assert!(check(&s).is_err());
        s.chat_key = Some(format!(" {} ", "k".repeat(43)));
        assert_eq!(
            check(&s).ok().and_then(|c| c.chat_key),
            Some("k".repeat(43))
        );
        s.contact_email = Some("help@".into());
        assert!(check(&s).is_err());
        s.contact_email = Some(" ".into());
        assert_eq!(check(&s).ok().map(|c| c.contact_email), Some(None));
        s.faq.push(FaqItem {
            question: BTreeMap::from([("en".into(), " ".into())]),
            answer: BTreeMap::from([("en".into(), "x".into())]),
        });
        assert!(check(&s).is_err());
    }

    #[test]
    fn contact_messages_are_checked() {
        let ok = ContactInput {
            name: " Karim ".into(),
            email: " karim@example.com ".into(),
            topic: "billing".into(),
            message: " Help ".into(),
        };
        let c = check_contact(&ok).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            (c.name.as_str(), c.email.as_str()),
            ("Karim", "karim@example.com")
        );
        for bad in [
            ContactInput {
                email: "no-at".into(),
                ..ok.clone()
            },
            ContactInput {
                topic: "spam".into(),
                ..ok.clone()
            },
            ContactInput {
                message: " ".into(),
                ..ok.clone()
            },
            ContactInput {
                name: String::new(),
                ..ok.clone()
            },
        ] {
            assert!(check_contact(&bad).is_err());
        }
        assert!(!looks_like_email("a b@c.d"));
        assert!(looks_like_email("a@b.co"));
    }
}
