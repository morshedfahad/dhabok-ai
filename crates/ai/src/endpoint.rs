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

#[cfg(test)]
mod tests {
    use super::*;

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
}
