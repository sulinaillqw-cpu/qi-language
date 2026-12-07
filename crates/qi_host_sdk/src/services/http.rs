//! Origin-authorized HTTP GET with finite transport deadlines and bounded output.
use super::{check, ServiceError};
use crate::OperationLimits;
use std::{
    collections::BTreeSet,
    io::Read,
    time::{Duration, Instant},
};
use url::Url;

#[derive(Debug, Clone)]
pub struct HttpConfig {
    allowed_origins: BTreeSet<String>,
    pub connect_timeout: Duration,
    pub read_timeout: Duration,
    pub total_timeout: Duration,
    pub max_response_bytes: usize,
    pub max_header_bytes: usize,
}
impl Default for HttpConfig {
    fn default() -> Self {
        Self {
            allowed_origins: BTreeSet::new(),
            connect_timeout: Duration::from_secs(2),
            read_timeout: Duration::from_secs(1),
            total_timeout: Duration::from_secs(10),
            max_response_bytes: 16 * 1024 * 1024,
            max_header_bytes: 64 * 1024,
        }
    }
}
impl HttpConfig {
    pub fn allow_origin(&mut self, origin: &str) -> Result<(), ServiceError> {
        let url = validated_url(origin)?;
        if url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
            return Err(ServiceError::new(
                "InvalidOrigin",
                "allow_origin requires a scheme, host and optional port",
            ));
        }
        self.allowed_origins
            .insert(url.origin().ascii_serialization());
        Ok(())
    }
}
#[derive(Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, Vec<u8>)>,
    pub body: Vec<u8>,
}
pub struct HttpClient {
    config: HttpConfig,
}
impl HttpClient {
    pub fn new(config: HttpConfig) -> Result<Self, ServiceError> {
        if config.connect_timeout.is_zero()
            || config.read_timeout.is_zero()
            || config.total_timeout.is_zero()
        {
            return Err(ServiceError::new(
                "InvalidHttpConfig",
                "HTTP timeouts must be positive",
            ));
        }
        Ok(Self { config })
    }
    pub fn get(&self, url: &str, control: &OperationLimits) -> Result<HttpResponse, ServiceError> {
        check(control)?;
        let url = validated_url(url)?;
        if !self
            .config
            .allowed_origins
            .contains(&url.origin().ascii_serialization())
        {
            return Err(ServiceError::new(
                "OriginNotAllowed",
                "HTTP origin is outside the explicit allow list",
            ));
        }
        let remaining = control
            .execution
            .execution
            .deadline
            .map(|end| end.saturating_duration_since(Instant::now()))
            .unwrap_or(self.config.total_timeout);
        if remaining.is_zero() {
            return Err(ServiceError::new(
                "DeadlineExceeded",
                "request deadline expired",
            ));
        }
        let total = self.config.total_timeout.min(remaining);
        let config = ureq::Agent::config_builder()
            .proxy(None)
            .http_status_as_error(false)
            .max_redirects(0)
            .max_response_header_size(self.config.max_header_bytes)
            .timeout_global(Some(total))
            .timeout_connect(Some(self.config.connect_timeout.min(total)))
            .timeout_per_read(Some(self.config.read_timeout.min(total)))
            .build();
        let agent = ureq::Agent::new_with_config(config);
        let sent = agent.get(url.as_str()).call();
        check(control)?;
        let mut response =
            sent.map_err(|error| ServiceError::new("HttpFailed", error.to_string()))?;
        let status = response.status().as_u16();
        let mut header_bytes = 0usize;
        let mut headers = Vec::new();
        for (name, value) in response.headers() {
            let size = name.as_str().len().saturating_add(value.as_bytes().len());
            if size > self.config.max_header_bytes.saturating_sub(header_bytes) {
                return Err(ServiceError::new(
                    "HeaderLimitExceeded",
                    "HTTP headers exceed configured bytes",
                ));
            }
            header_bytes += size;
            headers.push((name.as_str().to_owned(), value.as_bytes().to_vec()));
        }
        if response
            .headers()
            .get("content-length")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok())
            .is_some_and(|length| length > self.config.max_response_bytes as u64)
        {
            return Err(ServiceError::new(
                "ByteLimitExceeded",
                "HTTP body exceeds configured bytes",
            ));
        }
        let mut body = Vec::new();
        let mut buffer = [0u8; 8192];
        let mut reader = response.body_mut().as_reader();
        loop {
            check(control)?;
            let read = reader.read(&mut buffer);
            check(control)?;
            let count =
                read.map_err(|error| ServiceError::new("HttpReadFailed", error.to_string()))?;
            if count == 0 {
                break;
            }
            if count > self.config.max_response_bytes.saturating_sub(body.len()) {
                return Err(ServiceError::new(
                    "ByteLimitExceeded",
                    "HTTP body exceeds configured bytes",
                ));
            }
            body.extend_from_slice(&buffer[..count]);
        }
        Ok(HttpResponse {
            status,
            headers,
            body,
        })
    }
}
fn validated_url(text: &str) -> Result<Url, ServiceError> {
    if text.len() > 8192 {
        return Err(ServiceError::new("InvalidUrl", "URL exceeds 8192 bytes"));
    }
    let url =
        Url::parse(text).map_err(|error| ServiceError::new("InvalidUrl", error.to_string()))?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(ServiceError::new(
            "InvalidUrl",
            "HTTP URL requires a host and excludes user information",
        ));
    }
    Ok(url)
}
