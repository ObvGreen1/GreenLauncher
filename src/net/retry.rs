use super::*;

pub(crate) fn builder() -> ureq::AgentBuilder {
    let builder = ureq::AgentBuilder::new()
        .user_agent(UA)
        // One per download thread; the default of 1 means a new TLS handshake for most files.
        .max_idle_connections_per_host(16)
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(60));
    // Windows' own TLS, as browsers use: it trusts the certificates that antivirus and
    // filtering software install, and tolerates servers that hang up without a TLS goodbye.
    // Every download is length and hash checked, so a cut connection is still noticed.
    #[cfg(windows)]
    if let Ok(tls) = native_tls::TlsConnector::new() {
        return builder.tls_connector(std::sync::Arc::new(tls));
    }
    builder
}

pub(crate) const ATTEMPTS: u32 = 5;

/// Whether asking again could help.
pub(crate) enum Failure {
    Permanent(String),
    Transient(String),
}

impl Failure {
    pub(crate) fn from_ureq(error: ureq::Error, url: &str) -> Self {
        match error {
            ureq::Error::Status(code, _) => {
                let message = format!("HTTP {code} for {url}");
                if code == 408 || code == 429 || code >= 500 {
                    Failure::Transient(message)
                } else {
                    Failure::Permanent(message)
                }
            }
            other => Failure::Transient(other.to_string()),
        }
    }
}

/// Runs `work` again after a short pause while the failure looks temporary.
pub(crate) fn retry<T>(mut work: impl FnMut() -> std::result::Result<T, Failure>) -> Result<T> {
    let mut pause = Duration::from_millis(400);
    let mut attempt = 1;
    loop {
        match work() {
            Ok(value) => return Ok(value),
            Err(Failure::Permanent(e)) => return Err(e),
            Err(Failure::Transient(e)) if attempt == ATTEMPTS => return Err(format!("{e} (tried {ATTEMPTS} times)")),
            Err(Failure::Transient(_)) => {
                std::thread::sleep(pause);
                pause *= 2;
                attempt += 1;
            }
        }
    }
}
