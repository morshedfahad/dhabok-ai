//! Typed configuration from environment variables.
//!
//! The API fails fast at startup: every missing or invalid variable is
//! reported at once, by name, and values are never echoed back.

use std::fmt;
use std::net::SocketAddr;
use std::time::Duration;

use infrastructure::mail::{SmtpConfig, SmtpSecurity};
use infrastructure::storage::S3Config;
use infrastructure::telemetry::{LogFormat, TelemetryConfig};

/// A value that must never appear in logs or debug output.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

/// Deployment environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Environment {
    Development,
    Test,
    Staging,
    Production,
}

impl Environment {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Development => "development",
            Self::Test => "test",
            Self::Staging => "staging",
            Self::Production => "production",
        }
    }

    /// Staging and production must use TLS and secure defaults.
    #[must_use]
    pub const fn is_deployed(self) -> bool {
        matches!(self, Self::Staging | Self::Production)
    }
}

/// HTTP behaviour settings.
#[derive(Clone, Debug)]
pub struct HttpSettings {
    pub bind_addr: SocketAddr,
    /// Accept `X-Request-Id` from the caller. Enable only behind a trusted proxy.
    pub trust_incoming_request_id: bool,
    pub request_timeout: Duration,
    pub max_body_bytes: usize,
    /// Send `Strict-Transport-Security`. On in staging and production.
    pub hsts: bool,
}

/// How new passwords are checked against known leaks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BreachCheck {
    /// The bundled leaked-password list only (no network).
    Offline,
    /// The bundled list plus Have I Been Pwned's k-anonymity range API.
    Hibp { base_url: String },
}

/// Authentication settings.
#[derive(Clone, Debug)]
pub struct AuthSettings {
    /// Public URL of the web app; used in email links.
    pub app_base_url: String,
    /// The Admin Portal's address (`DHABOK_ADMIN_URL`), when set.
    pub admin_url: Option<String>,
    /// Origins allowed to make state-changing requests.
    pub allowed_origins: Vec<String>,
    /// Mark cookies `Secure`. Always on in staging and production.
    pub cookie_secure: bool,
    /// Read the client IP from `X-Forwarded-For` (only behind a trusted proxy).
    pub trust_forwarded_for: bool,
    pub breach_check: BreachCheck,
}

/// How the API logs in to PostgreSQL.
///
/// Staging and production use one login per role: the owner
/// (`DATABASE_URL`) only for migrations and the command line, and
/// `APP_DATABASE_URL` / `ADMIN_DATABASE_URL` for serving requests and the
/// worker, so those never hold the owner's password. Locally the owner login
/// serves too, switching to the restricted role on each connection.
#[derive(Clone, Debug)]
pub struct DatabaseLogins {
    pub owner: Option<Secret>,
    pub app: Option<Secret>,
    pub admin: Option<Secret>,
}

/// The logins that serve requests: separate role logins, or the owner login
/// that switches role (development and tests only).
pub enum ServingLogins<'a> {
    Separate { app: &'a str, admin: &'a str },
    Owner(&'a str),
}

impl DatabaseLogins {
    /// The owner login, for migrations and the command line.
    ///
    /// # Errors
    /// Returns a message when `DATABASE_URL` is not set.
    pub fn owner(&self) -> Result<&str, String> {
        self.owner
            .as_ref()
            .map(Secret::expose)
            .ok_or_else(|| "DATABASE_URL (the owner login) is required for this command".to_owned())
    }

    /// The logins for serving requests and the worker.
    ///
    /// # Errors
    /// In staging and production, returns a message unless both role logins
    /// are set: the API must not log in as the owner there.
    pub fn serving(&self, environment: Environment) -> Result<ServingLogins<'_>, String> {
        match (&self.app, &self.admin, &self.owner) {
            (Some(app), Some(admin), _) => Ok(ServingLogins::Separate {
                app: app.expose(),
                admin: admin.expose(),
            }),
            _ if environment.is_deployed() => Err(
                "APP_DATABASE_URL and ADMIN_DATABASE_URL are required in staging and production: \
                 the API and worker must not log in as the database owner"
                    .to_owned(),
            ),
            (_, _, Some(owner)) => Ok(ServingLogins::Owner(owner.expose())),
            _ => Err("DATABASE_URL is required".to_owned()),
        }
    }
}

/// Everything the API needs to start.
#[derive(Clone, Debug)]
pub struct AppConfig {
    pub environment: Environment,
    pub http: HttpSettings,
    pub database: DatabaseLogins,
    pub database_max_connections: u32,
    pub redis_url: Secret,
    pub storage: S3Config,
    pub smtp: SmtpConfig,
    pub telemetry: TelemetryConfig,
    pub auth: AuthSettings,
    /// Encrypts secrets stored in the database (`DHABOK_MASTER_KEY`).
    pub master_key: Secret,
    /// The browser worker (`BROWSER_WORKER_URL` and `BROWSER_WORKER_TOKEN`);
    /// `None` turns the browser tool off.
    pub browser: Option<(String, Secret)>,
}

/// The placeholder browser token in `.env.example`. Refused in staging and production.
pub const EXAMPLE_BROWSER_TOKEN: &str = "example-browser-token-change-me-0000";

/// The placeholder key in `.env.example`. Refused in staging and production.
pub const EXAMPLE_MASTER_KEY: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";

/// All configuration problems found, by variable name.
#[derive(Debug, PartialEq, Eq)]
pub struct ConfigError(pub Vec<String>);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "invalid configuration:")?;
        for problem in &self.0 {
            writeln!(f, "  - {problem}")?;
        }
        Ok(())
    }
}

impl std::error::Error for ConfigError {}

struct Reader<F> {
    lookup: F,
    problems: Vec<String>,
}

impl<F: Fn(&str) -> Option<String>> Reader<F> {
    fn get(&self, key: &str) -> Option<String> {
        (self.lookup)(key).filter(|v| !v.trim().is_empty())
    }

    fn required(&mut self, key: &str) -> String {
        self.get(key).unwrap_or_else(|| {
            self.problems.push(format!("{key} is required"));
            String::new()
        })
    }

    fn or(&self, key: &str, default: &str) -> String {
        self.get(key).unwrap_or_else(|| default.to_owned())
    }

    fn parse<T: std::str::FromStr>(&mut self, key: &str, default: T) -> T {
        match self.get(key) {
            None => default,
            Some(raw) => raw.parse().unwrap_or_else(|_| {
                self.problems.push(format!("{key} has an invalid value"));
                default
            }),
        }
    }

    fn flag(&mut self, key: &str, default: bool) -> bool {
        match self
            .get(key)
            .as_deref()
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            None => default,
            Some("true" | "1" | "yes") => true,
            Some("false" | "0" | "no") => false,
            Some(_) => {
                self.problems.push(format!("{key} must be true or false"));
                default
            }
        }
    }
}

impl AppConfig {
    /// Reads configuration from the process environment.
    ///
    /// # Errors
    /// Returns every missing or invalid variable.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    /// Reads configuration through a lookup function (used by tests).
    ///
    /// # Errors
    /// Returns every missing or invalid variable.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let mut r = Reader {
            lookup,
            problems: Vec::new(),
        };

        let environment = match r.or("APP_ENV", "development").as_str() {
            "development" => Environment::Development,
            "test" => Environment::Test,
            "staging" => Environment::Staging,
            "production" => Environment::Production,
            _ => {
                r.problems
                    .push("APP_ENV must be development, test, staging or production".to_owned());
                Environment::Development
            }
        };

        let bind_addr = r.parse("API_BIND_ADDR", SocketAddr::from(([0, 0, 0, 0], 8080)));
        let trust_incoming_request_id = r.flag("TRUST_INCOMING_REQUEST_ID", false);
        let request_timeout = Duration::from_secs(r.parse("REQUEST_TIMEOUT_SECS", 30_u64));
        let max_body_bytes = r.parse("MAX_BODY_BYTES", 1024 * 1024_usize);

        let database = DatabaseLogins {
            owner: r.get("DATABASE_URL").map(Secret),
            app: r.get("APP_DATABASE_URL").map(Secret),
            admin: r.get("ADMIN_DATABASE_URL").map(Secret),
        };
        if database.app.is_some() != database.admin.is_some() {
            r.problems
                .push("APP_DATABASE_URL and ADMIN_DATABASE_URL must be set together".to_owned());
        }
        if database.owner.is_none() && database.app.is_none() {
            r.problems.push("DATABASE_URL is required".to_owned());
        }
        let database_max_connections = r.parse("DATABASE_MAX_CONNECTIONS", 10_u32);
        let redis_url = Secret(r.required("REDIS_URL"));
        let master_key = Secret(r.required("DHABOK_MASTER_KEY"));
        if !master_key.0.is_empty()
            && infrastructure::crypto::SecretBox::from_key_text(&master_key.0).is_err()
        {
            r.problems.push(
                "DHABOK_MASTER_KEY must be 32 random bytes as 64 hex characters (openssl rand -hex 32)"
                    .to_owned(),
            );
        }

        // The browser worker is optional; when set it needs a long token.
        let browser = match (r.get("BROWSER_WORKER_URL"), r.get("BROWSER_WORKER_TOKEN")) {
            (None, _) => None,
            (Some(url), token) => {
                let token = token.unwrap_or_default();
                if token.trim().len() < 24 {
                    r.problems.push(
                        "BROWSER_WORKER_TOKEN must be at least 24 characters (openssl rand -hex 24)"
                            .to_owned(),
                    );
                }
                Some((
                    url.trim().trim_end_matches('/').to_owned(),
                    Secret(token.trim().to_owned()),
                ))
            }
        };

        let storage = S3Config {
            endpoint: r.required("S3_ENDPOINT"),
            region: r.or("S3_REGION", "us-east-1"),
            bucket: r.required("S3_BUCKET"),
            access_key_id: r.required("S3_ACCESS_KEY_ID"),
            secret_access_key: r.required("S3_SECRET_ACCESS_KEY"),
            allow_http: r.flag("S3_ALLOW_HTTP", false),
        };

        let security = match r.or("SMTP_SECURITY", "starttls").as_str() {
            "none" => SmtpSecurity::None,
            "starttls" => SmtpSecurity::StartTls,
            "tls" => SmtpSecurity::Tls,
            _ => {
                r.problems
                    .push("SMTP_SECURITY must be none, starttls or tls".to_owned());
                SmtpSecurity::StartTls
            }
        };
        let smtp = SmtpConfig {
            host: r.required("SMTP_HOST"),
            port: r.parse("SMTP_PORT", 587_u16),
            security,
            username: r.get("SMTP_USERNAME"),
            password: r.get("SMTP_PASSWORD"),
            from: r.required("MAIL_FROM"),
        };

        let log_format = match r.or("LOG_FORMAT", "json").as_str() {
            "json" => LogFormat::Json,
            "pretty" => LogFormat::Pretty,
            _ => {
                r.problems
                    .push("LOG_FORMAT must be json or pretty".to_owned());
                LogFormat::Json
            }
        };
        let telemetry = TelemetryConfig {
            service_name: r.or("OTEL_SERVICE_NAME", "dhabok-api"),
            service_version: env!("CARGO_PKG_VERSION").to_owned(),
            environment: environment.as_str().to_owned(),
            log_format,
            log_filter: r.or("RUST_LOG", "info"),
            otlp_endpoint: r.get("OTEL_EXPORTER_OTLP_ENDPOINT"),
        };

        // The site address is set in one place. In order of precedence:
        // DHABOK_PUBLIC_URL (full URL, e.g. https://app.example.com), else
        // http://DHABOK_PUBLIC_HOST:DHABOK_WEB_PORT (an IP or host name).
        // APP_BASE_URL is still accepted as an older name for the full URL.
        let web_port = r.or("DHABOK_WEB_PORT", "6080");
        let app_base_url = r
            .get("DHABOK_PUBLIC_URL")
            .or_else(|| r.get("APP_BASE_URL"))
            .unwrap_or_else(|| {
                let host = r.or("DHABOK_PUBLIC_HOST", "localhost");
                format!("http://{}:{web_port}", host.trim())
            })
            .trim()
            .trim_end_matches('/')
            .to_owned();
        // The admin site (Admin Portal) has its own address, e.g.
        // https://admin.example.com, served by the same edge proxy.
        let admin_url = r
            .get("DHABOK_ADMIN_URL")
            .map(|u| u.trim().trim_end_matches('/').to_owned())
            .filter(|u| !u.is_empty());
        // The site and admin addresses are always allowed. Locally, the same
        // port on this machine is too, including admin.localhost (browsers
        // send *.localhost here). ALLOWED_ORIGINS adds extra origins only.
        let mut allowed_origins = vec![app_base_url.clone()];
        allowed_origins.extend(admin_url.clone());
        if !environment.is_deployed() {
            allowed_origins.push(format!("http://localhost:{web_port}"));
            allowed_origins.push(format!("http://127.0.0.1:{web_port}"));
            allowed_origins.push(format!("http://admin.localhost:{web_port}"));
        }
        allowed_origins.extend(
            r.get("ALLOWED_ORIGINS")
                .unwrap_or_default()
                .split(',')
                .map(|o| o.trim().trim_end_matches('/').to_owned())
                .filter(|o| !o.is_empty()),
        );
        let mut seen = std::collections::HashSet::new();
        allowed_origins.retain(|o| seen.insert(o.clone()));
        let cookie_secure = r.flag("COOKIE_SECURE", environment.is_deployed());
        let trust_forwarded_for = r.flag("TRUST_FORWARDED_FOR", false);
        let breach_check = match r.or("PASSWORD_BREACH_CHECK", "offline").as_str() {
            "offline" => BreachCheck::Offline,
            "hibp" => BreachCheck::Hibp {
                base_url: r.or("HIBP_BASE_URL", "https://api.pwnedpasswords.com"),
            },
            _ => {
                r.problems
                    .push("PASSWORD_BREACH_CHECK must be offline or hibp".to_owned());
                BreachCheck::Offline
            }
        };

        if environment.is_deployed() {
            if !cookie_secure {
                r.problems
                    .push("COOKIE_SECURE must be true in staging and production".to_owned());
            }
            if !app_base_url.starts_with("https://") {
                r.problems
                    .push("APP_BASE_URL must use https in staging and production".to_owned());
            }
            if admin_url
                .as_ref()
                .is_some_and(|u| !u.starts_with("https://"))
            {
                r.problems
                    .push("DHABOK_ADMIN_URL must use https in staging and production".to_owned());
            }
            if storage.allow_http && !is_private_service(&storage.endpoint) {
                r.problems.push(
                    "S3_ALLOW_HTTP must be false in staging and production, unless S3_ENDPOINT \
                     is a service on the stack's private network (e.g. http://storage:8333)"
                        .to_owned(),
                );
            }
            if browser
                .as_ref()
                .is_some_and(|(_, token)| token.0 == EXAMPLE_BROWSER_TOKEN)
            {
                r.problems.push(
                    "BROWSER_WORKER_TOKEN must not be the example token in staging and production"
                        .to_owned(),
                );
            }
            if master_key.0.trim() == EXAMPLE_MASTER_KEY {
                r.problems.push(
                    "DHABOK_MASTER_KEY must not be the example key in staging and production"
                        .to_owned(),
                );
            }
            if security == SmtpSecurity::None {
                r.problems
                    .push("SMTP_SECURITY=none is not allowed in staging and production".to_owned());
            }
        }

        if !r.problems.is_empty() {
            return Err(ConfigError(r.problems));
        }

        Ok(Self {
            browser,
            environment,
            http: HttpSettings {
                bind_addr,
                trust_incoming_request_id,
                request_timeout,
                max_body_bytes,
                hsts: environment.is_deployed(),
            },
            database,
            database_max_connections,
            redis_url,
            storage,
            smtp,
            telemetry,
            auth: AuthSettings {
                admin_url,
                app_base_url,
                allowed_origins,
                cookie_secure,
                trust_forwarded_for,
                breach_check,
            },
            master_key,
        })
    }
}

/// Whether `endpoint` names a service on the stack's private network: an
/// `http://` address whose host is a single-label name such as `storage`
/// (Docker's DNS), never a domain, IP address or localhost. Plain HTTP to such
/// a service never leaves the internal network, so staging and production
/// allow it for object storage.
fn is_private_service(endpoint: &str) -> bool {
    let Some(rest) = endpoint.trim().strip_prefix("http://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or_default();
    if authority.contains('@') {
        return false;
    }
    let host = authority.split(':').next().unwrap_or_default();
    !host.is_empty()
        && host != "localhost"
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && !host.chars().all(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn local() -> HashMap<&'static str, &'static str> {
        HashMap::from([
            (
                "DATABASE_URL",
                "postgres://dhabok:pw-secret@localhost/dhabok",
            ),
            ("REDIS_URL", "redis://localhost:6379"),
            ("S3_ENDPOINT", "http://localhost:8333"),
            ("S3_BUCKET", "dhabok-local"),
            ("S3_ACCESS_KEY_ID", "key"),
            ("S3_SECRET_ACCESS_KEY", "s3-secret"),
            ("S3_ALLOW_HTTP", "true"),
            ("SMTP_HOST", "localhost"),
            ("SMTP_PORT", "1025"),
            ("SMTP_SECURITY", "none"),
            ("MAIL_FROM", "Dhabok AI <no-reply@localhost>"),
            ("DHABOK_MASTER_KEY", EXAMPLE_MASTER_KEY),
        ])
    }

    fn load(vars: &HashMap<&str, &str>) -> Result<AppConfig, ConfigError> {
        AppConfig::from_lookup(|k| vars.get(k).map(|v| (*v).to_owned()))
    }

    #[test]
    fn loads_local_defaults() {
        let cfg = load(&local());
        assert!(cfg.is_ok());
        if let Ok(cfg) = cfg {
            assert_eq!(cfg.environment, Environment::Development);
            assert_eq!(cfg.http.bind_addr.port(), 8080);
            assert!(!cfg.http.trust_incoming_request_id);
            assert!(!cfg.http.hsts);
        }
    }

    #[test]
    fn reports_every_missing_variable_by_name() {
        let err = load(&HashMap::new()).err();
        let problems = err.map(|e| e.0).unwrap_or_default();
        for key in [
            "DATABASE_URL",
            "REDIS_URL",
            "S3_ENDPOINT",
            "S3_BUCKET",
            "S3_ACCESS_KEY_ID",
            "S3_SECRET_ACCESS_KEY",
            "SMTP_HOST",
            "MAIL_FROM",
            "DHABOK_MASTER_KEY",
        ] {
            assert!(problems.iter().any(|p| p.starts_with(key)), "missing {key}");
        }
    }

    #[test]
    fn production_rejects_insecure_transport() {
        let mut vars = local();
        vars.insert("APP_ENV", "production");
        let problems = load(&vars).err().map(|e| e.0).unwrap_or_default();
        assert!(problems.iter().any(|p| p.starts_with("S3_ALLOW_HTTP")));
        assert!(problems.iter().any(|p| p.starts_with("SMTP_SECURITY")));
        assert!(problems.iter().any(|p| p.starts_with("APP_BASE_URL")));
        assert!(problems.iter().any(|p| p.starts_with("DHABOK_MASTER_KEY")));
    }

    #[test]
    fn master_key_must_be_32_bytes_and_is_never_echoed() {
        let mut vars = local();
        vars.insert("DHABOK_MASTER_KEY", "too-short-key-value");
        let problems = load(&vars).err().map(|e| e.0).unwrap_or_default();
        assert!(problems.iter().any(|p| p.starts_with("DHABOK_MASTER_KEY")));
        assert!(!problems.join(" ").contains("too-short-key-value"));
        vars.insert("DHABOK_MASTER_KEY", "ab".repeat(32).leak());
        assert!(load(&vars).is_ok());
        assert!(!format!("{:?}", load(&vars)).contains(&"ab".repeat(32)));
    }

    #[test]
    fn auth_defaults_for_local_development() {
        let cfg = load(&local());
        let auth = cfg.map(|c| c.auth).ok();
        let auth = auth.unwrap_or_else(|| panic!("config should load"));
        assert_eq!(auth.app_base_url, "http://localhost:6080");
        assert_eq!(
            auth.allowed_origins,
            vec![
                "http://localhost:6080".to_owned(),
                "http://127.0.0.1:6080".to_owned(),
                "http://admin.localhost:6080".to_owned()
            ]
        );
        assert!(!auth.cookie_secure);
        assert!(!auth.trust_forwarded_for);
        assert_eq!(auth.breach_check, BreachCheck::Offline);
    }

    #[test]
    fn allowed_origins_can_be_listed() {
        let mut vars = local();
        vars.insert(
            "ALLOWED_ORIGINS",
            "http://localhost:3010/, http://127.0.0.1:3010",
        );
        vars.insert("PASSWORD_BREACH_CHECK", "hibp");
        let auth = load(&vars).map(|c| c.auth).ok();
        let auth = auth.unwrap_or_else(|| panic!("config should load"));
        assert_eq!(auth.allowed_origins.len(), 5);
        assert_eq!(auth.allowed_origins[2], "http://admin.localhost:6080");
        assert_eq!(auth.allowed_origins[3], "http://localhost:3010");
        assert!(matches!(auth.breach_check, BreachCheck::Hibp { .. }));
    }

    #[test]
    fn site_address_comes_from_one_setting() {
        let mut vars = local();
        vars.insert("DHABOK_PUBLIC_HOST", "203.0.113.7");
        vars.insert("DHABOK_WEB_PORT", "7000");
        let auth = load(&vars).map(|c| c.auth).ok();
        let auth = auth.unwrap_or_else(|| panic!("config should load"));
        assert_eq!(auth.app_base_url, "http://203.0.113.7:7000");
        assert_eq!(auth.allowed_origins[0], "http://203.0.113.7:7000");
        assert!(
            auth.allowed_origins
                .contains(&"http://localhost:7000".to_owned())
        );

        // A full URL (a domain with HTTPS) wins over the host and port.
        vars.insert("DHABOK_PUBLIC_URL", "https://app.example.com/");
        let auth = load(&vars).map(|c| c.auth).ok();
        let auth = auth.unwrap_or_else(|| panic!("config should load"));
        assert_eq!(auth.app_base_url, "https://app.example.com");
    }

    #[test]
    fn production_allows_only_the_site_address() {
        let mut vars = local();
        vars.insert("APP_ENV", "production");
        vars.insert("COOKIE_SECURE", "true");
        vars.insert("S3_ALLOW_HTTP", "false");
        vars.insert("SMTP_SECURITY", "tls");
        vars.insert("DHABOK_PUBLIC_URL", "https://app.example.com");
        vars.insert("DHABOK_MASTER_KEY", "7e".repeat(32).leak());
        let auth = load(&vars).map(|c| c.auth);
        let auth = auth.unwrap_or_else(|e| panic!("config should load: {e}"));
        assert_eq!(auth.allowed_origins, vec!["https://app.example.com"]);

        // The admin site's address is allowed too, and must also use HTTPS.
        vars.insert("DHABOK_ADMIN_URL", "https://admin.example.com/");
        let auth = load(&vars).map(|c| c.auth);
        let auth = auth.unwrap_or_else(|e| panic!("config should load: {e}"));
        assert_eq!(
            auth.allowed_origins,
            vec!["https://app.example.com", "https://admin.example.com"]
        );
        vars.insert("DHABOK_ADMIN_URL", "http://admin.example.com");
        let msg = load(&vars).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(msg.contains("DHABOK_ADMIN_URL must use https"), "{msg}");
    }

    #[test]
    fn production_allows_plain_http_only_to_private_storage() {
        let mut vars = local();
        vars.insert("APP_ENV", "production");
        vars.insert("COOKIE_SECURE", "true");
        vars.insert("SMTP_SECURITY", "tls");
        vars.insert("DHABOK_PUBLIC_URL", "https://app.example.com");
        vars.insert("DHABOK_MASTER_KEY", "7e".repeat(32).leak());
        vars.insert("S3_ALLOW_HTTP", "true");
        vars.insert("S3_ENDPOINT", "http://storage:8333");
        assert!(
            load(&vars).is_ok(),
            "the stack's own storage service is allowed"
        );
        for endpoint in [
            "http://localhost:8333",
            "http://10.0.0.5:8333",
            "http://files.example.com",
            "http://user@storage:8333",
            "https://storage:8333.example.com",
        ] {
            vars.insert("S3_ENDPOINT", endpoint);
            let msg = load(&vars).err().map(|e| e.to_string()).unwrap_or_default();
            assert!(
                msg.contains("S3_ALLOW_HTTP must be false"),
                "{endpoint}: {msg}"
            );
        }
    }

    #[test]
    fn deployed_api_must_use_separate_database_logins() {
        let mut vars = local();
        vars.insert("APP_ENV", "production");
        vars.insert("COOKIE_SECURE", "true");
        vars.insert("SMTP_SECURITY", "tls");
        vars.insert("S3_ALLOW_HTTP", "false");
        vars.insert("DHABOK_PUBLIC_URL", "https://app.example.com");
        vars.insert("DHABOK_MASTER_KEY", "7e".repeat(32).leak());
        // The owner login alone loads (the migration job), but can't serve.
        let config = load(&vars).unwrap_or_else(|e| panic!("config should load: {e}"));
        assert!(config.database.owner().is_ok());
        let msg = config
            .database
            .serving(config.environment)
            .err()
            .unwrap_or_default();
        assert!(msg.contains("APP_DATABASE_URL"), "{msg}");

        // Both role logins: serving uses them; the API container needs no owner login.
        vars.remove("DATABASE_URL");
        vars.insert("APP_DATABASE_URL", "postgres://dhabok_app:a@db/dhabok");
        vars.insert("ADMIN_DATABASE_URL", "postgres://dhabok_admin:b@db/dhabok");
        let config = load(&vars).unwrap_or_else(|e| panic!("config should load: {e}"));
        assert!(matches!(
            config.database.serving(config.environment),
            Ok(ServingLogins::Separate { app, admin })
                if app.contains("dhabok_app") && admin.contains("dhabok_admin")
        ));
        assert!(config.database.owner().is_err());

        // They come as a pair.
        vars.remove("ADMIN_DATABASE_URL");
        let msg = load(&vars).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(msg.contains("must be set together"), "{msg}");
    }

    #[test]
    fn development_serves_with_the_owner_login() {
        let config = load(&local()).unwrap_or_else(|e| panic!("config should load: {e}"));
        assert!(matches!(
            config.database.serving(config.environment),
            Ok(ServingLogins::Owner(_))
        ));
    }

    #[test]
    fn invalid_values_are_named_but_not_echoed() {
        let mut vars = local();
        vars.insert("REQUEST_TIMEOUT_SECS", "soon-secret");
        let msg = load(&vars).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(msg.contains("REQUEST_TIMEOUT_SECS"));
        assert!(!msg.contains("soon-secret"));
    }

    #[test]
    fn debug_output_hides_secrets() {
        let cfg = load(&local());
        let out = format!("{cfg:?}");
        assert!(!out.contains("pw-secret"));
        assert!(!out.contains("s3-secret"));
    }
}
