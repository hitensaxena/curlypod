//! Optional integration with curlyos-core: pipe listening activity into its
//! memory via POST /api/ingest. Fire-and-forget; failures are ignored so the
//! player never blocks or errors on the integration.

use serde_json::json;

const DEFAULT_BASE: &str = "http://localhost:8643";

/// Resolve the curlyos base URL from config. Empty => default localhost;
/// the literal "off" disables the integration entirely.
pub fn base_url(configured: &str) -> Option<String> {
    let c = configured.trim();
    if c.eq_ignore_ascii_case("off") {
        None
    } else if c.is_empty() {
        Some(DEFAULT_BASE.to_string())
    } else {
        Some(c.trim_end_matches('/').to_string())
    }
}

/// Send a note to curlyos memory in the background. Returns immediately.
pub fn ingest(base: String, text: String) {
    tokio::spawn(async move {
        let client = reqwest::Client::new();
        let _ = client
            .post(format!("{base}/api/ingest"))
            .json(&json!({
                "text": text,
                "source_ref": "curlypod",
                "kind": "fact",
            }))
            .timeout(std::time::Duration::from_secs(8))
            .send()
            .await;
    });
}
