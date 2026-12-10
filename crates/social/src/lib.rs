//! Social media accounts an organization connects: posting, comments and
//! results. Each platform is a module with the same few calls; Facebook
//! Pages and Instagram business accounts (Meta's Graph API) come first.
//!
//! Nothing here stores anything: the caller seals tokens and keeps posts.

pub mod linkedin;
pub mod messaging;
pub mod meta;
pub mod tiktok;
pub mod x;
pub mod youtube;

use serde::{Deserialize, Serialize};

/// Where every platform is reached.
#[derive(Debug, Clone)]
pub struct Endpoints {
    pub meta: meta::Endpoints,
    pub linkedin: linkedin::Endpoints,
    pub x: x::Endpoints,
    pub youtube: youtube::Endpoints,
    pub tiktok: tiktok::Endpoints,
}

impl Endpoints {
    #[must_use]
    pub fn live() -> Self {
        Self {
            meta: meta::Endpoints::live(),
            linkedin: linkedin::Endpoints::live(),
            x: x::Endpoints::live(),
            youtube: youtube::Endpoints::live(),
            tiktok: tiktok::Endpoints::live(),
        }
    }

    /// Every platform at one stand-in address (tests): Meta at `base`,
    /// LinkedIn under `base/li`, X under `base/x`, Google (`YouTube`) under
    /// `base/yt`, `TikTok` under `base/tt`.
    #[must_use]
    pub fn at(base: &str) -> Self {
        Self {
            meta: meta::Endpoints {
                graph: base.to_owned(),
                dialog: format!("{base}/dialog/oauth"),
            },
            linkedin: linkedin::Endpoints {
                api: format!("{base}/li"),
                oauth: format!("{base}/li/oauth/v2"),
            },
            x: x::Endpoints {
                api: format!("{base}/x"),
                authorize: format!("{base}/x/i/oauth2/authorize"),
            },
            youtube: youtube::Endpoints {
                api: format!("{base}/yt"),
                upload: format!("{base}/yt/upload"),
                oauth: format!("{base}/yt/oauth"),
                authorize: format!("{base}/yt/o/oauth2/v2/auth"),
            },
            tiktok: tiktok::Endpoints {
                api: format!("{base}/tt"),
                authorize: format!("{base}/tt/v2/auth/authorize/"),
            },
        }
    }
}

/// Platforms an account can be on.
pub const PLATFORMS: &[&str] = &[
    "facebook",
    "instagram",
    "whatsapp",
    "linkedin",
    "x",
    "youtube",
    "tiktok",
];

/// Why a call failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SocialError {
    /// The token was refused or expired: the account must be connected again.
    #[error("the platform refused the token")]
    Reconnect,
    /// The account lacks a permission the call needs.
    #[error("missing permission on the platform")]
    Permission,
    #[error("rate limited by the platform")]
    RateLimited,
    /// The platform refused the request (`code` is its own, shortened).
    #[error("the platform refused the request: {0}")]
    Rejected(String),
    /// Couldn't connect, timed out, or the platform failed.
    #[error("the platform can't be reached")]
    Unavailable,
    #[error("unexpected answer from the platform")]
    BadResponse,
    /// The post can't go to this platform as it is (Instagram needs a picture).
    #[error("this platform needs a picture")]
    NeedsPicture,
}

impl SocialError {
    /// A short, stable code for records and the site.
    #[must_use]
    pub fn code(&self) -> &str {
        match self {
            Self::Reconnect => "reconnect",
            Self::Permission => "permission",
            Self::RateLimited => "rate_limited",
            Self::Rejected(_) => "rejected",
            Self::Unavailable => "unavailable",
            Self::BadResponse => "bad_response",
            Self::NeedsPicture => "needs_picture",
        }
    }

    /// Worth trying again later.
    #[must_use]
    pub const fn retryable(&self) -> bool {
        matches!(self, Self::RateLimited | Self::Unavailable)
    }
}

/// Tokens for platforms whose access tokens run out and are refreshed (X,
/// YouTube, TikTok); kept sealed as one text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tokens {
    #[serde(rename = "a")]
    pub access: String,
    #[serde(rename = "r")]
    pub refresh: String,
    /// Unix time the access token stops working.
    #[serde(rename = "x")]
    pub expires_at: i64,
}

impl Tokens {
    /// Read back from what was kept.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }

    /// To keep (sealed).
    #[must_use]
    pub fn to_text(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Needs refreshing before use (less than a minute left).
    #[must_use]
    pub const fn stale(&self, now: i64) -> bool {
        self.expires_at - 60 <= now
    }
}

/// Platforms whose tokens are [`Tokens`] (refreshed by the worker).
#[must_use]
pub fn refreshes(platform: &str) -> bool {
    matches!(platform, "x" | "youtube" | "tiktok")
}

/// A connectable account found after consent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundAccount {
    /// `facebook`, `instagram`, …
    pub platform: String,
    /// The platform's id for the account.
    pub external_id: String,
    pub name: String,
    /// The token to act as this account (to be sealed).
    pub token: String,
}

/// A published post.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Published {
    pub external_id: String,
    pub url: Option<String>,
}

/// A post's results so far.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Metrics {
    pub likes: i64,
    pub comments: i64,
    pub shares: i64,
}

/// A comment on a post.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comment {
    pub external_id: String,
    pub author: String,
    pub text: String,
    /// As the platform gave it (RFC 3339 or similar).
    pub posted_at: Option<String>,
}

/// Longest post text each platform accepts, in characters.
#[must_use]
pub fn max_text(platform: &str) -> usize {
    match platform {
        "facebook" => 63_206,
        "instagram" => 2_200,
        "linkedin" => 3_000,
        "x" => 280,
        "youtube" => 5_000,
        "tiktok" => 2_200,
        "whatsapp" => 4_096,
        _ => 2_000,
    }
}

/// Whether people can post to the platform's feed (WhatsApp is messages only).
#[must_use]
pub fn can_post(platform: &str) -> bool {
    platform != "whatsapp"
}

/// Whether the platform's messages can come into the inbox.
#[must_use]
pub fn can_message(platform: &str) -> bool {
    matches!(platform, "facebook" | "instagram" | "whatsapp")
}

/// Whether a platform takes a video (`YouTube` needs one; `TikTok` takes a
/// picture or a video; the others take pictures only).
#[must_use]
pub fn takes_video(platform: &str) -> bool {
    matches!(platform, "youtube" | "tiktok")
}

/// Whether a platform can post text without a picture.
#[must_use]
pub fn text_only_ok(platform: &str) -> bool {
    matches!(platform, "facebook" | "linkedin" | "x")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_platform_rules() {
        assert_eq!(max_text("instagram"), 2_200);
        assert!(text_only_ok("facebook"));
        assert!(!text_only_ok("instagram"));
        assert!(!can_post("whatsapp"));
        assert!(can_message("whatsapp") && !can_message("x"));
        assert!(takes_video("youtube") && !takes_video("instagram"));
        assert!(refreshes("x") && !refreshes("linkedin"));
        let t = Tokens {
            access: "a".into(),
            refresh: "r".into(),
            expires_at: 1000,
        };
        assert_eq!(Tokens::parse(&t.to_text()), Some(t.clone()));
        assert!(t.stale(950) && !t.stale(900));
        assert_eq!(SocialError::Reconnect.code(), "reconnect");
        assert!(SocialError::RateLimited.retryable());
        assert!(!SocialError::Permission.retryable());
    }
}
