use super::traits::{Tool, ToolResult};
use crate::security::SecurityPolicy;
use async_trait::async_trait;
use reqwest::{header, Client};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

/// HTTP GET tool for fetching data from public APIs and web endpoints.
///
/// Security constraints:
/// - HTTPS only (or HTTP for explicitly allowed domains)
/// - Domain allowlist required
/// - No local/private hosts
/// - 30-second timeout
/// - Rate limited via SecurityPolicy
pub struct HttpGetTool {
    client: Client,
    security: Arc<SecurityPolicy>,
    allowed_domains: Vec<String>,
    allow_http: bool,
}

impl HttpGetTool {
    pub fn new(
        security: Arc<SecurityPolicy>,
        allowed_domains: Vec<String>,
        allow_http: bool,
    ) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(10))
            .user_agent("ZeroClaw/1.0")
            .redirect(reqwest::redirect::Policy::limited(5))
            .build()
            .unwrap_or_else(|_| Client::new());

        Self {
            client,
            security,
            allowed_domains: normalize_allowed_domains(allowed_domains),
            allow_http,
        }
    }

    fn validate_url(&self, raw_url: &str) -> anyhow::Result<String> {
        let url = raw_url.trim();

        if url.is_empty() {
            anyhow::bail!("URL cannot be empty");
        }

        if url.chars().any(char::is_whitespace) {
            anyhow::bail!("URL cannot contain whitespace");
        }

        let is_https = url.starts_with("https://");
        let is_http = url.starts_with("http://");

        if !is_https && !is_http {
            anyhow::bail!("URL must start with http:// or https://");
        }

        if is_http && !self.allow_http {
            anyhow::bail!("HTTP URLs are disabled. Only HTTPS is allowed. Set [http_tool].allow_http = true to enable HTTP.");
        }

        if self.allowed_domains.is_empty() {
            anyhow::bail!(
                "HTTP tool is enabled but no allowed_domains are configured. Add [http_tool].allowed_domains in config.toml (use [\"*\"] to allow all domains)"
            );
        }

        let host = extract_host(url)?;

        if is_private_or_local_host(&host) {
            anyhow::bail!("Blocked local/private host: {host}");
        }

        if !host_matches_allowlist(&host, &self.allowed_domains) {
            anyhow::bail!("Host '{host}' is not in http_tool.allowed_domains");
        }

        Ok(url.to_string())
    }
}

#[async_trait]
impl Tool for HttpGetTool {
    fn name(&self) -> &str {
        "http_get"
    }

    fn description(&self) -> &str {
        "Fetch data from a URL using HTTP GET. Returns the response body as text. Useful for accessing REST APIs, JSON endpoints, XML feeds, or any web content that doesn't require JavaScript rendering. Examples: weather APIs, public data endpoints, RSS feeds."
    }

    fn parameters_schema(&self) -> serde_json::Value {
        json!({
            "type": "object",
            "properties": {
                "url": {
                    "type": "string",
                    "description": "The URL to fetch (must be in allowed_domains)"
                },
                "headers": {
                    "type": "object",
                    "description": "Optional HTTP headers as key-value pairs (e.g., {\"Accept\": \"application/json\"})",
                    "additionalProperties": {"type": "string"}
                }
            },
            "required": ["url"]
        })
    }

    async fn execute(&self, args: serde_json::Value) -> anyhow::Result<ToolResult> {
        let url = args
            .get("url")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("Missing 'url' parameter"))?;

        if !self.security.can_act() {
            return Ok(ToolResult {
                success: false,
                output: String::new(),
                error: Some("Action blocked: autonomy is read-only".into()),
            });
        }

        if !self.security.record_action() {
            return Ok(ToolResult {
                success: false,
                output: String::new(),
                error: Some("Action blocked: rate limit exceeded".into()),
            });
        }

        let url = match self.validate_url(url) {
            Ok(v) => v,
            Err(e) => {
                return Ok(ToolResult {
                    success: false,
                    output: String::new(),
                    error: Some(e.to_string()),
                })
            }
        };

        // Build request with optional headers
        let mut request = self.client.get(&url);

        if let Some(headers_obj) = args.get("headers").and_then(|v| v.as_object()) {
            for (key, value) in headers_obj {
                if let Some(value_str) = value.as_str() {
                    if let Ok(header_name) = header::HeaderName::from_bytes(key.as_bytes()) {
                        if let Ok(header_value) = header::HeaderValue::from_str(value_str) {
                            request = request.header(header_name, header_value);
                        }
                    }
                }
            }
        }

        // Execute request
        match request.send().await {
            Ok(response) => {
                let status = response.status();
                let status_code = status.as_u16();

                if !status.is_success() {
                    return Ok(ToolResult {
                        success: false,
                        output: String::new(),
                        error: Some(format!("HTTP {status_code}: {}", status.canonical_reason().unwrap_or("Unknown error"))),
                    });
                }

                match response.text().await {
                    Ok(body) => Ok(ToolResult {
                        success: true,
                        output: body,
                        error: None,
                    }),
                    Err(e) => Ok(ToolResult {
                        success: false,
                        output: String::new(),
                        error: Some(format!("Failed to read response body: {e}")),
                    }),
                }
            }
            Err(e) => Ok(ToolResult {
                success: false,
                output: String::new(),
                error: Some(format!("HTTP request failed: {e}")),
            }),
        }
    }
}

// ── Helper functions (reused from browser_open) ────────────────────

fn normalize_allowed_domains(domains: Vec<String>) -> Vec<String> {
    let mut normalized = domains
        .into_iter()
        .filter_map(|d| normalize_domain(&d))
        .collect::<Vec<_>>();
    normalized.sort_unstable();
    normalized.dedup();
    normalized
}

fn normalize_domain(raw: &str) -> Option<String> {
    let mut d = raw.trim().to_lowercase();
    if d.is_empty() {
        return None;
    }

    if let Some(stripped) = d.strip_prefix("https://") {
        d = stripped.to_string();
    } else if let Some(stripped) = d.strip_prefix("http://") {
        d = stripped.to_string();
    }

    if let Some((host, _)) = d.split_once('/') {
        d = host.to_string();
    }

    d = d.trim_start_matches('.').trim_end_matches('.').to_string();

    if let Some((host, _)) = d.split_once(':') {
        d = host.to_string();
    }

    if d.is_empty() || d.chars().any(char::is_whitespace) {
        return None;
    }

    Some(d)
}

fn extract_host(url: &str) -> anyhow::Result<String> {
    let rest = if let Some(stripped) = url.strip_prefix("https://") {
        stripped
    } else if let Some(stripped) = url.strip_prefix("http://") {
        stripped
    } else {
        anyhow::bail!("URL must start with http:// or https://");
    };

    let authority = rest
        .split(['/', '?', '#'])
        .next()
        .ok_or_else(|| anyhow::anyhow!("Invalid URL"))?;

    if authority.is_empty() {
        anyhow::bail!("URL must include a host");
    }

    if authority.contains('@') {
        anyhow::bail!("URL userinfo is not allowed");
    }

    if authority.starts_with('[') {
        anyhow::bail!("IPv6 hosts are not supported");
    }

    let host = authority
        .split(':')
        .next()
        .unwrap_or_default()
        .trim()
        .trim_end_matches('.')
        .to_lowercase();

    if host.is_empty() {
        anyhow::bail!("URL must include a valid host");
    }

    Ok(host)
}

fn host_matches_allowlist(host: &str, allowed_domains: &[String]) -> bool {
    if allowed_domains.iter().any(|d| d == "*") {
        return true;
    }

    allowed_domains.iter().any(|domain| {
        host == domain
            || host
                .strip_suffix(domain)
                .is_some_and(|prefix| prefix.ends_with('.'))
    })
}

fn is_private_or_local_host(host: &str) -> bool {
    let has_local_tld = host
        .rsplit('.')
        .next()
        .is_some_and(|label| label == "local");

    if host == "localhost" || host.ends_with(".localhost") || has_local_tld || host == "::1" {
        return true;
    }

    if let Some([a, b, _, _]) = parse_ipv4(host) {
        return a == 0
            || a == 10
            || a == 127
            || (a == 169 && b == 254)
            || (a == 172 && (16..=31).contains(&b))
            || (a == 192 && b == 168)
            || (a == 100 && (64..=127).contains(&b));
    }

    false
}

fn parse_ipv4(host: &str) -> Option<[u8; 4]> {
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() != 4 {
        return None;
    }

    let mut octets = [0_u8; 4];
    for (i, part) in parts.iter().enumerate() {
        octets[i] = part.parse::<u8>().ok()?;
    }
    Some(octets)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::security::{AutonomyLevel, SecurityPolicy};

    fn test_tool(allowed_domains: Vec<&str>, allow_http: bool) -> HttpGetTool {
        let security = Arc::new(SecurityPolicy {
            autonomy: AutonomyLevel::Supervised,
            ..SecurityPolicy::default()
        });
        HttpGetTool::new(
            security,
            allowed_domains.into_iter().map(String::from).collect(),
            allow_http,
        )
    }

    #[test]
    fn validate_accepts_https() {
        let tool = test_tool(vec!["example.com"], false);
        let got = tool.validate_url("https://example.com/api").unwrap();
        assert_eq!(got, "https://example.com/api");
    }

    #[test]
    fn validate_accepts_http_when_enabled() {
        let tool = test_tool(vec!["example.com"], true);
        let got = tool.validate_url("http://example.com/api").unwrap();
        assert_eq!(got, "http://example.com/api");
    }

    #[test]
    fn validate_rejects_http_by_default() {
        let tool = test_tool(vec!["example.com"], false);
        let err = tool.validate_url("http://example.com").unwrap_err().to_string();
        assert!(err.contains("HTTP URLs are disabled"));
    }

    #[test]
    fn validate_accepts_subdomain() {
        let tool = test_tool(vec!["example.com"], false);
        assert!(tool.validate_url("https://api.example.com/v1").is_ok());
    }

    #[test]
    fn validate_rejects_localhost() {
        let tool = test_tool(vec!["*"], false);
        let err = tool
            .validate_url("https://localhost:8080")
            .unwrap_err()
            .to_string();
        assert!(err.contains("local/private"));
    }

    #[test]
    fn validate_rejects_private_ip() {
        let tool = test_tool(vec!["*"], false);
        let err = tool
            .validate_url("https://192.168.1.1")
            .unwrap_err()
            .to_string();
        assert!(err.contains("local/private"));
    }

    #[test]
    fn validate_rejects_allowlist_miss() {
        let tool = test_tool(vec!["example.com"], false);
        let err = tool
            .validate_url("https://google.com")
            .unwrap_err()
            .to_string();
        assert!(err.contains("allowed_domains"));
    }

    #[test]
    fn wildcard_allows_all_domains() {
        let tool = test_tool(vec!["*"], false);
        assert!(tool.validate_url("https://example.com").is_ok());
        assert!(tool.validate_url("https://google.com").is_ok());
        assert!(tool.validate_url("https://api.weather.gov").is_ok());
    }

    #[test]
    fn normalize_domain_strips_scheme() {
        let got = normalize_domain("https://api.example.com/path").unwrap();
        assert_eq!(got, "api.example.com");
    }

    #[test]
    fn extract_host_handles_ports_and_paths() {
        assert_eq!(extract_host("https://example.com:8080/path").unwrap(), "example.com");
        assert_eq!(extract_host("https://api.weather.gov/gridpoints").unwrap(), "api.weather.gov");
    }

    #[tokio::test]
    async fn execute_blocks_readonly_mode() {
        let security = Arc::new(SecurityPolicy {
            autonomy: AutonomyLevel::ReadOnly,
            ..SecurityPolicy::default()
        });
        let tool = HttpGetTool::new(security, vec!["example.com".into()], false);
        let result = tool
            .execute(json!({"url": "https://example.com"}))
            .await
            .unwrap();
        assert!(!result.success);
        assert!(result.error.unwrap().contains("read-only"));
    }

    #[tokio::test]
    async fn execute_blocks_when_rate_limited() {
        let security = Arc::new(SecurityPolicy {
            max_actions_per_hour: 0,
            ..SecurityPolicy::default()
        });
        let tool = HttpGetTool::new(security, vec!["example.com".into()], false);
        let result = tool
            .execute(json!({"url": "https://example.com"}))
            .await
            .unwrap();
        assert!(!result.success);
        assert!(result.error.unwrap().contains("rate limit"));
    }
}
