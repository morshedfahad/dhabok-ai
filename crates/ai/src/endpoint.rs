//! Which provider endpoints may be used. The server sends the API key there,
//! so only HTTPS addresses on the provider's own domains are accepted; this
//! also keeps a staff account from pointing the server at internal hosts.

use url::Url;

/// Host suffixes of Azure OpenAI resources.
const AZURE_SUFFIXES: [&str; 2] = [".openai.azure.com", ".cognitiveservices.azure.com"];

/// Where endpoints may point.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EndpointPolicy {
    /// HTTPS on the provider's domains only.
    #[default]
    Strict,
    /// Also `http://127.0.0.1:<port>`: tests with a stand-in provider only.
    AllowLocalForTests,
}

/// Checks an Azure OpenAI endpoint and returns it normalized, as
/// `https://<resource>.openai.azure.com` (no path, no trailing slash).
///
/// # Errors
/// `Err(())` when it isn't an allowed address.
#[allow(clippy::result_unit_err)]
pub fn check_azure(value: &str, policy: EndpointPolicy) -> Result<String, ()> {
    let url = Url::parse(value.trim()).map_err(|_| ())?;
    if !url.username().is_empty() || url.password().is_some() || url.query().is_some() {
        return Err(());
    }
    let host = url.host_str().ok_or(())?.to_ascii_lowercase();
    // Azure shows the address in several forms; the server adds the API
    // path itself, so these are accepted and dropped.
    let path_ok = matches!(
        url.path().trim_end_matches('/'),
        "" | "/openai" | "/openai/v1"
    );
    let allowed = match url.scheme() {
        "https" => {
            url.port().is_none()
                && AZURE_SUFFIXES
                    .iter()
                    .any(|s| host.ends_with(s) && host.len() > s.len())
        }
        "http" => policy == EndpointPolicy::AllowLocalForTests && host == "127.0.0.1",
        _ => false,
    };
    if !allowed || !path_ok {
        return Err(());
    }
    Ok(match url.port() {
        Some(port) => format!("{}://{host}:{port}", url.scheme()),
        None => format!("{}://{host}", url.scheme()),
    })
}

/// Checks the endpoint of a provider with one public address (`openai`:
/// `https://api.openai.com`, `anthropic`: `https://api.anthropic.com`) and
/// returns it normalized. Empty means that address.
///
/// # Errors
/// `Err(())` when it isn't that address (or, in tests, `http://127.0.0.1`).
#[allow(clippy::result_unit_err)]
pub fn check_direct(kind: &str, value: &str, policy: EndpointPolicy) -> Result<String, ()> {
    let host = match kind {
        "openai" => "api.openai.com",
        "anthropic" => "api.anthropic.com",
        _ => return Err(()),
    };
    let value = value.trim();
    if value.is_empty() {
        return Ok(format!("https://{host}"));
    }
    let url = Url::parse(value).map_err(|_| ())?;
    if !url.username().is_empty() || url.password().is_some() || url.query().is_some() {
        return Err(());
    }
    let path_ok = matches!(url.path().trim_end_matches('/'), "" | "/v1");
    let got = url.host_str().ok_or(())?.to_ascii_lowercase();
    match url.scheme() {
        "https" if got == host && url.port().is_none() && path_ok => Ok(format!("https://{host}")),
        "http" if policy == EndpointPolicy::AllowLocalForTests && got == "127.0.0.1" && path_ok => {
            Ok(format!("http://127.0.0.1:{}", url.port().ok_or(())?))
        }
        _ => Err(()),
    }
}

/// Host suffix of Azure Speech regional endpoints, and the hosts the server
/// actually calls for listening and speaking.
const SPEECH_SUFFIX: &str = ".api.cognitive.microsoft.com";
const STT_SUFFIX: &str = ".stt.speech.microsoft.com";
const TTS_SUFFIX: &str = ".tts.speech.microsoft.com";

/// Checks an Azure Speech endpoint and returns it normalized, as
/// `https://<region>.api.cognitive.microsoft.com`. Azure shows the regional
/// address in that form; the listening and speaking addresses of the same
/// region (`<region>.stt.speech…`, `<region>.tts.speech…`) are accepted too.
///
/// # Errors
/// `Err(())` when it isn't an allowed address.
#[allow(clippy::result_unit_err)]
pub fn check_azure_speech(value: &str, policy: EndpointPolicy) -> Result<String, ()> {
    let url = Url::parse(value.trim()).map_err(|_| ())?;
    if !url.username().is_empty() || url.password().is_some() || url.query().is_some() {
        return Err(());
    }
    let host = url.host_str().ok_or(())?.to_ascii_lowercase();
    let path_ok = matches!(
        url.path().trim_end_matches('/'),
        "" | "/sts/v1.0/issuetoken"
    );
    if !path_ok {
        return Err(());
    }
    match url.scheme() {
        "https" if url.port().is_none() => {
            let region = [SPEECH_SUFFIX, STT_SUFFIX, TTS_SUFFIX]
                .iter()
                .find_map(|s| host.strip_suffix(s))
                .ok_or(())?;
            let ok = !region.is_empty()
                && region.len() <= 32
                && region
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
            if ok {
                Ok(format!("https://{region}{SPEECH_SUFFIX}"))
            } else {
                Err(())
            }
        }
        "http" if policy == EndpointPolicy::AllowLocalForTests && host == "127.0.0.1" => {
            Ok(match url.port() {
                Some(port) => format!("http://{host}:{port}"),
                None => format!("http://{host}"),
            })
        }
        _ => Err(()),
    }
}

/// The listening and speaking base addresses for a checked speech endpoint.
/// A test stand-in (`http://127.0.0.1:…`) serves both itself.
#[must_use]
pub fn speech_hosts(endpoint: &str) -> (String, String) {
    match endpoint
        .strip_prefix("https://")
        .and_then(|h| h.strip_suffix(SPEECH_SUFFIX))
    {
        Some(region) => (
            format!("https://{region}{STT_SUFFIX}"),
            format!("https://{region}{TTS_SUFFIX}"),
        ),
        None => (endpoint.to_owned(), endpoint.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speech_endpoints() {
        let ok = |v| check_azure_speech(v, EndpointPolicy::Strict);
        assert_eq!(
            ok("https://southeastasia.api.cognitive.microsoft.com/"),
            Ok("https://southeastasia.api.cognitive.microsoft.com".to_owned())
        );
        assert_eq!(
            ok("https://EastUS.tts.speech.microsoft.com"),
            Ok("https://eastus.api.cognitive.microsoft.com".to_owned())
        );
        assert!(ok("https://eastus.api.cognitive.microsoft.com/sts/v1.0/issuetoken").is_ok());
        for bad in [
            "http://eastus.api.cognitive.microsoft.com",
            "https://evil.com",
            "https://api.cognitive.microsoft.com",
            "https://a.b.api.cognitive.microsoft.com",
            "https://eastus.api.cognitive.microsoft.com:444",
            "https://eastus.api.cognitive.microsoft.com/other",
            "https://u:p@eastus.api.cognitive.microsoft.com",
            "http://127.0.0.1:9000",
        ] {
            assert!(ok(bad).is_err(), "{bad}");
        }
        assert_eq!(
            check_azure_speech("http://127.0.0.1:9000", EndpointPolicy::AllowLocalForTests),
            Ok("http://127.0.0.1:9000".to_owned())
        );
        assert_eq!(
            speech_hosts("https://eastus.api.cognitive.microsoft.com"),
            (
                "https://eastus.stt.speech.microsoft.com".to_owned(),
                "https://eastus.tts.speech.microsoft.com".to_owned()
            )
        );
        assert_eq!(
            speech_hosts("http://127.0.0.1:9000").0,
            "http://127.0.0.1:9000"
        );
    }

    #[test]
    fn accepts_azure_resources_only() {
        assert_eq!(
            check_azure("https://Acme-AI.openai.azure.com/", EndpointPolicy::Strict),
            Ok("https://acme-ai.openai.azure.com".to_owned())
        );
        assert!(
            check_azure(
                "https://x.cognitiveservices.azure.com",
                EndpointPolicy::Strict
            )
            .is_ok()
        );
        for bad in [
            "http://acme.openai.azure.com",
            "https://openai.azure.com",
            "https://acme.openai.azure.com.evil.example",
            "https://evil.example/acme.openai.azure.com",
            "https://acme.openai.azure.com:8443",
            "https://acme.openai.azure.com/openai/deployments",
            "https://user:pw@acme.openai.azure.com",
            "https://acme.openai.azure.com/?x=1",
            "http://127.0.0.1:8080",
            "file:///etc/passwd",
            "not a url",
        ] {
            assert!(check_azure(bad, EndpointPolicy::Strict).is_err(), "{bad}");
        }
    }

    #[test]
    fn local_stand_ins_only_when_allowed() {
        assert_eq!(
            check_azure("http://127.0.0.1:4010", EndpointPolicy::AllowLocalForTests),
            Ok("http://127.0.0.1:4010".to_owned())
        );
        assert!(check_azure("http://localhost:4010", EndpointPolicy::AllowLocalForTests).is_err());
        assert!(check_azure("http://10.0.0.5:80", EndpointPolicy::AllowLocalForTests).is_err());
    }

    #[test]
    fn direct_providers_have_one_address() {
        let s = EndpointPolicy::Strict;
        assert_eq!(
            check_direct("anthropic", "", s),
            Ok("https://api.anthropic.com".into())
        );
        assert_eq!(
            check_direct("openai", "https://api.openai.com/v1/", s),
            Ok("https://api.openai.com".into())
        );
        assert!(check_direct("openai", "https://evil.example/v1", s).is_err());
        assert!(check_direct("anthropic", "http://127.0.0.1:9", s).is_err());
        assert!(
            check_direct(
                "anthropic",
                "http://127.0.0.1:9",
                EndpointPolicy::AllowLocalForTests
            )
            .is_ok()
        );
    }
}
