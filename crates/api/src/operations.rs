//! Wiring of the operations: who can execute them, and who knows about them.

use crate::models::OperationResponse;
use crate::state::PositionUpdate;
use crate::store::StrategyStore;
use async_trait::async_trait;
use clmm_lp_execution::prelude::{
    Alert, AlertLevel, AlertType, ExecutionGuard, Operation, OperationStatus, PositionMonitor,
};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::broadcast;

/// Only the replica with the leader lock executes. It is checked in the database.
pub(crate) struct LeaderGuard(pub Arc<StrategyStore>);

#[async_trait]
impl ExecutionGuard for LeaderGuard {
    async fn may_execute(&self) -> bool {
        self.0.lead().await
    }
}

/// Operations finished in this replica since it started.
#[derive(Default)]
pub struct OperationMetrics(Mutex<BTreeMap<(&'static str, &'static str), u64>>);

impl OperationMetrics {
    fn record(&self, operation: &Operation) {
        let key = (operation.request.kind(), operation.status.as_str());
        let mut counters = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        *counters.entry(key).or_default() += 1;
    }

    /// Returns the operations by kind and status.
    #[must_use]
    pub fn finished(&self) -> Vec<((&'static str, &'static str), u64)> {
        let counters = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        counters.iter().map(|(key, count)| (*key, *count)).collect()
    }
}

/// Tells the changes of the operations to the clients, and their end to the alert
/// channels.
pub(crate) fn on_change(
    monitor: Arc<PositionMonitor>,
    metrics: Arc<OperationMetrics>,
    updates: broadcast::Sender<PositionUpdate>,
) -> impl Fn(&Operation) + Send + Sync + 'static {
    move |operation| {
        let position = operation.request.position().or(operation.new_position);
        let _ = updates.send(PositionUpdate {
            update_type: "operation_update".to_string(),
            position_address: position.map(|p| p.to_string()).unwrap_or_default(),
            timestamp: operation.updated_at,
            data: serde_json::json!(OperationResponse::from(operation)),
        });

        if operation.status == OperationStatus::Running {
            return;
        }
        metrics.record(operation);
        monitor.wake();
        let kind = operation.request.kind();
        let (level, message) = match &operation.error {
            Some(error) => (
                AlertLevel::Critical,
                format!("Operation {kind} failed: {error}"),
            ),
            None => (AlertLevel::Info, format!("Operation {kind} done")),
        };
        let mut alert = Alert::new(level, AlertType::Custom("Operation".to_string()), message)
            .with_pool(&operation.pool);
        if let Some(position) = position {
            alert = alert.with_position(&position);
        }
        let monitor = monitor.clone();
        tokio::spawn(async move { monitor.notify(alert).await });
    }
}
