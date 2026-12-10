//! Messages people send to an organization's Facebook Page, Instagram
//! account or WhatsApp number, as Meta's webhook delivers them.
//!
//! Meta signs each delivery with the app secret (`X-Hub-Signature-256`);
//! the subscription is confirmed with a verify token derived from the same
//! secret, so staff only enter the app ID and secret.

use hmac::{Hmac, KeyInit as _, Mac as _};
use serde_json::Value;
use sha2::Sha256;
use subtle::ConstantTimeEq as _;

/// One message that came in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inbound {
    /// `facebook`, `instagram` or `whatsapp` (the account it came to).
    pub platform: String,
    /// The account's id: Page id, Instagram account id, WhatsApp number id.
    pub account: String,
    /// Who wrote: their id on the platform (a phone number on WhatsApp).
    pub sender: String,
    /// Their name, when the platform says it (WhatsApp does).
    pub sender_name: Option<String>,
    /// The platform's message id (to ignore repeats).
    pub message_id: String,
    /// The text, or a short note for a picture, voice message or file.
    pub text: String,
}

/// Longest text kept from one message.
pub const TEXT_MAX: usize = 4000;

fn mac(secret: &str) -> Option<Hmac<Sha256>> {
    Hmac::<Sha256>::new_from_slice(secret.as_bytes()).ok()
}

/// The token Meta sends back when the webhook is set up.
#[must_use]
pub fn verify_token(app_secret: &str) -> String {
    let Some(mut m) = mac(app_secret) else {
        return String::new();
    };
    m.update(b"dhabok-webhook-verify");
    hex::encode(m.finalize().into_bytes())[..32].to_owned()
}

/// Whether `header` (`sha256=<hex>`) signs `body` with the app secret.
#[must_use]
pub fn signed(app_secret: &str, body: &[u8], header: &str) -> bool {
    let Some(given) = header.strip_prefix("sha256=") else {
        return false;
    };
    let Some(mut m) = mac(app_secret) else {
        return false;
    };
    m.update(body);
    let expected = hex::encode(m.finalize().into_bytes());
    bool::from(expected.as_bytes().ct_eq(given.trim().as_bytes()))
}

/// A signature header for `body` (tests and stand-ins).
#[must_use]
pub fn sign(app_secret: &str, body: &[u8]) -> String {
    let Some(mut m) = mac(app_secret) else {
        return String::new();
    };
    m.update(body);
    format!("sha256={}", hex::encode(m.finalize().into_bytes()))
}

fn s(v: &Value, path: &str) -> Option<String> {
    v.pointer(path)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
}

fn clip(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .take(TEXT_MAX)
        .collect()
}

/// A note for a message without text (the inbox shows it; nothing is fetched).
fn attachment_note(kind: &str) -> String {
    match kind {
        "image" | "sticker" => "[picture]",
        "audio" | "voice" => "[voice message]",
        "video" => "[video]",
        "location" => "[location]",
        _ => "[file]",
    }
    .to_owned()
}

/// Reads the messages in one webhook delivery. Anything else in it (echoes
/// of the business's own messages, read receipts, status updates) is skipped.
#[must_use]
pub fn parse(body: &[u8]) -> Vec<Inbound> {
    let Ok(v) = serde_json::from_slice::<Value>(body) else {
        return Vec::new();
    };
    let object = v.get("object").and_then(Value::as_str).unwrap_or_default();
    let entries = v
        .get("entry")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::new();
    match object {
        "page" | "instagram" => {
            let platform = if object == "page" {
                "facebook"
            } else {
                "instagram"
            };
            for entry in &entries {
                let Some(account) = s(entry, "/id") else {
                    continue;
                };
                for m in entry
                    .get("messaging")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if m.pointer("/message/is_echo").and_then(Value::as_bool) == Some(true) {
                        continue;
                    }
                    let (Some(sender), Some(message_id)) =
                        (s(m, "/sender/id"), s(m, "/message/mid"))
                    else {
                        continue;
                    };
                    if sender == account {
                        continue;
                    }
                    let text = s(m, "/message/text").map(|t| clip(&t)).unwrap_or_else(|| {
                        let kind = s(m, "/message/attachments/0/type").unwrap_or_default();
                        attachment_note(&kind)
                    });
                    out.push(Inbound {
                        platform: platform.to_owned(),
                        account: account.clone(),
                        sender,
                        sender_name: None,
                        message_id,
                        text,
                    });
                }
            }
        }
        "whatsapp_business_account" => {
            for entry in &entries {
                for change in entry
                    .get("changes")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    let value = change.get("value").cloned().unwrap_or(Value::Null);
                    let Some(account) = s(&value, "/metadata/phone_number_id") else {
                        continue;
                    };
                    let contacts = value
                        .get("contacts")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    for m in value
                        .get("messages")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                    {
                        let (Some(sender), Some(message_id)) = (s(m, "/from"), s(m, "/id")) else {
                            continue;
                        };
                        let kind = s(m, "/type").unwrap_or_default();
                        let text = match kind.as_str() {
                            "text" => s(m, "/text/body").map(|t| clip(&t)),
                            "button" => s(m, "/button/text").map(|t| clip(&t)),
                            "interactive" => s(m, "/interactive/button_reply/title")
                                .or_else(|| s(m, "/interactive/list_reply/title")),
                            _ => None,
                        }
                        .unwrap_or_else(|| attachment_note(&kind));
                        let sender_name = contacts
                            .iter()
                            .find(|c| s(c, "/wa_id").as_deref() == Some(sender.as_str()))
                            .and_then(|c| s(c, "/profile/name"));
                        out.push(Inbound {
                            platform: "whatsapp".to_owned(),
                            account: account.clone(),
                            sender,
                            sender_name,
                            message_id,
                            text,
                        });
                    }
                }
            }
        }
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signatures_and_verify_token() {
        let body = br#"{"object":"page"}"#;
        let header = sign("secret", body);
        assert!(signed("secret", body, &header));
        assert!(!signed("other", body, &header));
        assert!(!signed("secret", b"changed", &header));
        assert!(!signed("secret", body, "md5=abc"));
        assert_eq!(verify_token("secret").len(), 32);
        assert_ne!(verify_token("secret"), verify_token("other"));
    }

    #[test]
    fn reads_messenger_instagram_and_whatsapp() {
        let page = br#"{"object":"page","entry":[{"id":"P1","messaging":[
            {"sender":{"id":"U1"},"recipient":{"id":"P1"},"message":{"mid":"m1","text":"Hello"}},
            {"sender":{"id":"P1"},"recipient":{"id":"U1"},"message":{"mid":"m2","text":"echo","is_echo":true}},
            {"sender":{"id":"U1"},"recipient":{"id":"P1"},"message":{"mid":"m3","attachments":[{"type":"image"}]}},
            {"sender":{"id":"U1"},"recipient":{"id":"P1"},"read":{"watermark":1}}]}]}"#;
        let got = parse(page);
        assert_eq!(got.len(), 2);
        assert_eq!(
            (got[0].platform.as_str(), got[0].text.as_str()),
            ("facebook", "Hello")
        );
        assert_eq!(got[1].text, "[picture]");

        let ig = br#"{"object":"instagram","entry":[{"id":"IG1","messaging":[
            {"sender":{"id":"S9"},"recipient":{"id":"IG1"},"message":{"mid":"i1","text":"Price?"}}]}]}"#;
        let got = parse(ig);
        assert_eq!(
            (got[0].platform.as_str(), got[0].account.as_str()),
            ("instagram", "IG1")
        );

        let wa = br#"{"object":"whatsapp_business_account","entry":[{"id":"W","changes":[{"field":"messages","value":{
            "metadata":{"phone_number_id":"N1"},
            "contacts":[{"wa_id":"8801700000000","profile":{"name":"Rahim"}}],
            "messages":[{"from":"8801700000000","id":"wamid.1","type":"text","text":{"body":"Assalamu alaikum"}}],
            "statuses":[]}}]}]}"#;
        let got = parse(wa);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].sender_name.as_deref(), Some("Rahim"));
        assert_eq!(got[0].account, "N1");
        assert!(parse(b"not json").is_empty());
    }
}
