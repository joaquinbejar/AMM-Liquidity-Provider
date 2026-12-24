//! Middleware components.

use crate::metrics::HttpMetrics;
use axum::{
    extract::{ConnectInfo, MatchedPath, Request, State},
    http::StatusCode,
    middleware::Next,
    response::Response,
};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use tokio::sync::RwLock;
use tracing::{debug, warn};

/// Logs and counts the requests.
pub async fn request_logging(
    State(metrics): State<Arc<HttpMetrics>>,
    request: Request,
    next: Next,
) -> Response {
    let method = request.method().clone();
    let uri = request.uri().clone();
    let start = std::time::Instant::now();

    // The pattern, not the path: each different path would be a new series
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map_or("unmatched", MatchedPath::as_str)
        .to_string();

    let response = next.run(request).await;

    let duration = start.elapsed();
    let status = response.status();

    metrics.record(&method, route, status.as_u16(), duration);

    debug!(
        method = %method,
        uri = %uri,
        status = %status,
        duration_ms = %duration.as_millis(),
        "Request completed"
    );

    response
}

/// Rate limiting state.
#[derive(Clone)]
pub struct RateLimiter {
    /// Request counts per IP.
    counts: Arc<RwLock<std::collections::HashMap<String, (u32, std::time::Instant)>>>,
    /// Maximum requests per minute.
    max_requests: u32,
}

impl RateLimiter {
    /// Creates a new rate limiter.
    pub fn new(max_requests: u32) -> Self {
        Self {
            counts: Arc::new(RwLock::new(std::collections::HashMap::new())),
            max_requests,
        }
    }

    /// Checks if a request is allowed.
    pub async fn check(&self, ip: &str) -> bool {
        let mut counts = self.counts.write().await;
        let now = std::time::Instant::now();

        // Clean up old entries
        counts.retain(|_, (_, time)| now.duration_since(*time).as_secs() < 60);

        let entry = counts.entry(ip.to_string()).or_insert((0, now));

        // Reset if more than a minute has passed
        if now.duration_since(entry.1).as_secs() >= 60 {
            *entry = (0, now);
        }

        if entry.0 >= self.max_requests {
            false
        } else {
            entry.0 += 1;
            true
        }
    }
}

/// Rate limiting middleware state.
#[derive(Clone)]
pub struct RateLimit {
    /// Shared limiter.
    pub limiter: RateLimiter,
    /// Whether to trust `X-Real-IP`. Only safe behind a proxy that overwrites it.
    pub trust_proxy: bool,
}

/// Rate limiting middleware, per client IP.
///
/// # Errors
/// Returns `429 Too Many Requests` once the client exceeds its quota.
pub async fn rate_limit(
    State(state): State<RateLimit>,
    request: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let ip = client_ip(&request, state.trust_proxy);

    if state.limiter.check(&ip).await {
        Ok(next.run(request).await)
    } else {
        warn!(ip = %ip, "Rate limit exceeded");
        Err(StatusCode::TOO_MANY_REQUESTS)
    }
}

/// Identifies the client by its address.
fn client_ip(request: &Request, trust_proxy: bool) -> String {
    if trust_proxy
        && let Some(value) = request.headers().get("X-Real-IP")
        && let Ok(value) = value.to_str()
        && let Ok(ip) = value.trim().parse::<IpAddr>()
    {
        return ip.to_string();
    }

    request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map_or_else(|| "unknown".to_string(), |info| info.0.ip().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;

    #[tokio::test]
    async fn quota_is_per_client() {
        let limiter = RateLimiter::new(1);

        assert!(limiter.check("10.0.0.1").await);
        assert!(!limiter.check("10.0.0.1").await);
        assert!(limiter.check("10.0.0.2").await);
    }

    #[test]
    fn proxy_header_is_ignored_unless_trusted() {
        let mut request = Request::new(Body::empty());
        request
            .headers_mut()
            .insert("X-Real-IP", "10.0.0.9".parse().unwrap());
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([10, 0, 0, 1], 1234))));

        assert_eq!(client_ip(&request, false), "10.0.0.1");
        assert_eq!(client_ip(&request, true), "10.0.0.9");
    }
}
