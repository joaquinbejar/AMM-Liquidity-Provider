//! Metrics in the text format of Prometheus.

use crate::state::AppState;
use axum::http::Method;
use clmm_lp_execution::prelude::CircuitState;
use rust_decimal::Decimal;
use std::collections::BTreeMap;
use std::fmt::{Display, Write};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

/// Upper bounds of the latency buckets, in seconds.
const BUCKETS: [f64; 11] = [
    0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0,
];

#[derive(Default)]
struct Histogram {
    /// Requests by bucket, not accumulated. The last one has no bound.
    buckets: [u64; BUCKETS.len() + 1],
    sum: f64,
}

/// Counters of the HTTP requests.
#[derive(Default)]
pub struct HttpMetrics {
    /// By method, route and status. Routes are patterns, never real paths.
    requests: Mutex<BTreeMap<(&'static str, String, u16), Histogram>>,
}

impl HttpMetrics {
    /// Records a request.
    pub fn record(&self, method: &Method, route: String, status: u16, elapsed: Duration) {
        let method = match *method {
            Method::GET => "GET",
            Method::POST => "POST",
            Method::PUT => "PUT",
            Method::DELETE => "DELETE",
            Method::OPTIONS => "OPTIONS",
            Method::HEAD => "HEAD",
            // Clients can invent methods, and each one would be a new series
            _ => "OTHER",
        };
        let seconds = elapsed.as_secs_f64();
        let bucket = BUCKETS.partition_point(|bound| *bound < seconds);

        let mut requests = self.requests.lock().unwrap_or_else(PoisonError::into_inner);
        let histogram = requests.entry((method, route, status)).or_default();
        histogram.buckets[bucket] += 1;
        histogram.sum += seconds;
    }

    fn write(&self, out: &mut Text) {
        let requests = self.requests.lock().unwrap_or_else(PoisonError::into_inner);

        out.header("http_requests_total", "counter", "HTTP requests");
        for ((method, handler, status), histogram) in requests.iter() {
            let labels = labels(method, handler, *status);
            let count: u64 = histogram.buckets.iter().sum();
            out.value("http_requests_total", &labels, count);
        }

        let name = "http_request_duration_seconds";
        out.header(name, "histogram", "Duration of the HTTP requests");
        for ((method, handler, status), histogram) in requests.iter() {
            let labels = labels(method, handler, *status);
            let mut count = 0;
            for (requests, bound) in histogram.buckets.iter().zip(
                BUCKETS
                    .iter()
                    .map(f64::to_string)
                    .chain(["+Inf".to_string()]),
            ) {
                count += requests;
                let labels = format!("{labels},le=\"{bound}\"");
                out.value(&format!("{name}_bucket"), &labels, count);
            }
            out.value(&format!("{name}_sum"), &labels, histogram.sum);
            out.value(&format!("{name}_count"), &labels, count);
        }
    }
}

fn labels(method: &str, handler: &str, status: u16) -> String {
    format!("method=\"{method}\",handler=\"{handler}\",status=\"{status}\"")
}

/// Text being written.
struct Text(String);

impl Text {
    fn header(&mut self, name: &str, kind: &str, help: &str) {
        let _ = writeln!(self.0, "# HELP {name} {help}\n# TYPE {name} {kind}");
    }

    fn value(&mut self, name: &str, labels: &str, value: impl Display) {
        let _ = if labels.is_empty() {
            writeln!(self.0, "{name} {value}")
        } else {
            writeln!(self.0, "{name}{{{labels}}} {value}")
        };
    }

    fn gauge(&mut self, name: &str, help: &str, value: impl Display) {
        self.header(name, "gauge", help);
        self.value(name, "", value);
    }
}

/// Host of an endpoint. The rest of the URL often has an API key.
fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    authority.rsplit('@').next().unwrap_or_default()
}

/// Writes every metric.
pub async fn render(state: &AppState) -> String {
    let mut out = Text(String::new());
    state.http_metrics.write(&mut out);

    let clients = state.position_updates.receiver_count() + state.alert_updates.receiver_count();
    out.gauge("clmm_websocket_clients", "WebSocket connections", clients);
    out.gauge(
        "clmm_leader",
        "Whether this replica executes strategies",
        u8::from(state.supervisor.is_leader()),
    );
    out.gauge(
        "clmm_strategies_running",
        "Strategies running in this replica",
        state.supervisor.running().await,
    );
    // Without the database there is no value, instead of a wrong one
    if let Ok(running) = state.operator.store().running().await {
        out.gauge(
            "clmm_operations_running",
            "Operations not finished, in any replica",
            running.len(),
        );
    }
    let name = "clmm_operations_total";
    out.header(name, "counter", "Operations finished in this replica");
    for ((kind, status), count) in state.operation_metrics.finished() {
        out.value(name, &format!("kind=\"{kind}\",status=\"{status}\""), count);
    }
    let breaker = state.circuit_breaker.state().await;
    out.gauge(
        "clmm_circuit_breaker_open",
        "Whether the circuit breaker is open",
        u8::from(breaker == CircuitState::Open),
    );

    let positions = state.monitor.get_positions().await;
    out.gauge(
        "clmm_positions_total",
        "Positions followed",
        positions.len(),
    );
    let label = |p: &clmm_lp_execution::prelude::MonitoredPosition| {
        format!("position_address=\"{}\",pool=\"{}\"", p.address, p.pool)
    };
    let name = "clmm_position_in_range";
    out.header(name, "gauge", "Whether the position is in range");
    for position in &positions {
        out.value(name, &label(position), u8::from(position.in_range));
    }
    let valued: Vec<_> = positions
        .iter()
        .filter(|p| p.pnl.valued_at.is_some())
        .collect();
    type Value = fn(&clmm_lp_execution::prelude::PositionPnL) -> Decimal;
    let values: [(&str, &str, Value); 4] = [
        (
            "clmm_position_value_usd",
            "Value of the position, without fees",
            |pnl| pnl.current_value_usd,
        ),
        (
            "clmm_position_fees_earned_usd",
            "Fees earned since tracking started",
            |pnl| pnl.fees_usd,
        ),
        (
            "clmm_position_net_pnl_usd",
            "Net PnL since tracking started",
            |pnl| pnl.net_pnl_usd,
        ),
        (
            "clmm_position_impermanent_loss_percent",
            "Impermanent loss (5 is a 5% loss)",
            |pnl| -pnl.il_pct * Decimal::ONE_HUNDRED,
        ),
    ];
    for (name, help, value) in values {
        out.header(name, "gauge", help);
        for position in &valued {
            out.value(name, &label(position), value(&position.pnl).normalize());
        }
    }

    // Two endpoints of the same provider share the host: the worst one counts
    let mut endpoints: BTreeMap<String, (bool, f64)> = BTreeMap::new();
    for (url, health) in state.provider.get_health_status().await {
        let entry = endpoints
            .entry(host(&url).to_string())
            .or_insert((true, 0.0));
        entry.0 &= health.is_healthy;
        entry.1 = entry.1.max(health.avg_response_time_ms / 1000.0);
    }
    out.header("clmm_rpc_health", "gauge", "Whether the RPC endpoint works");
    for (endpoint, (healthy, _)) in &endpoints {
        let labels = format!("endpoint=\"{endpoint}\"");
        out.value("clmm_rpc_health", &labels, u8::from(*healthy));
    }
    out.header("clmm_rpc_latency_seconds", "gauge", "Mean RPC latency");
    for (endpoint, (_, latency)) in &endpoints {
        let labels = format!("endpoint=\"{endpoint}\"");
        out.value("clmm_rpc_latency_seconds", &labels, latency);
    }

    out.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn histogram_buckets_accumulate() {
        let metrics = HttpMetrics::default();
        for millis in [3, 5, 300, 60_000] {
            let elapsed = Duration::from_millis(millis);
            metrics.record(&Method::GET, "/pools/{address}".into(), 200, elapsed);
        }

        let mut out = Text(String::new());
        metrics.write(&mut out);

        let labels = r#"method="GET",handler="/pools/{address}",status="200""#;
        let name = "http_request_duration_seconds";
        for line in [
            format!("http_requests_total{{{labels}}} 4"),
            format!(r#"{name}_bucket{{{labels},le="0.005"}} 2"#),
            format!(r#"{name}_bucket{{{labels},le="0.5"}} 3"#),
            format!(r#"{name}_bucket{{{labels},le="+Inf"}} 4"#),
            format!("{name}_count{{{labels}}} 4"),
        ] {
            assert!(out.0.contains(&line), "{line}\n{}", out.0);
        }
    }

    #[test]
    fn endpoints_do_not_leak_their_keys() {
        for url in [
            "https://rpc.example.com/v2/secret",
            "https://user:secret@rpc.example.com?api-key=secret",
            "https://rpc.example.com?api-key=secret",
        ] {
            assert_eq!(host(url), "rpc.example.com");
        }
    }
}
