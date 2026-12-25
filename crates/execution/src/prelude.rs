//! Prelude module for convenient imports.
//!
//! This module re-exports the most commonly used types from the crate.
//!
//! # Example
//!
//! ```rust
//! use clmm_lp_execution::prelude::*;
//! ```

// Alerts
pub use crate::alerts::{
    Alert, AlertData, AlertLevel, AlertRule, AlertType, ConsoleNotifier, DiscordNotifier,
    FileNotifier, MultiNotifier, Notifier, RuleCondition, RuleContext, RulesEngine,
    TelegramNotifier, WebhookNotifier,
};

// Emergency
pub use crate::emergency::{
    CircuitBreaker, CircuitBreakerConfig, CircuitBreakerStats, CircuitState,
};

// Errors
pub use crate::error::ExecutionError;

// Monitor
pub use crate::monitor::{
    BaselineStore, MemoryBaselineStore, MonitorConfig, MonitorEvent, MonitoredPosition,
    PnLBaseline, PnLTracker, PoolPnL, PoolPositions, PortfolioMetrics, PositionMonitor,
    PositionPnL, PriceSource, RealizedPnL,
};

// Operations
pub use crate::operations::{
    ExecutionGuard, MemoryOperationStore, Operation, OperationLimits, OperationRequest,
    OperationStatus, OperationStore, Operator, PoolTotals, Step,
};

// Scheduler
pub use crate::scheduler::{Schedule, ScheduleBuilder, ScheduledTask, Scheduler, TaskEvent};

// Strategy
pub use crate::strategy::{
    Decision, DecisionConfig, DecisionContext, DecisionEngine, DecisionRecord, ExecutorConfig,
    FeeGrowth, MemoryJournal, Outcome, PaybackCheck, RebalanceRule, StrategyExecutor,
    StrategyJournal,
};

// Sync
pub use crate::sync::{AccountListener, AccountUpdate};

// Transaction
pub use crate::transaction::{
    PendingTransaction, PriorityLevel, Simulation, TransactionConfig, TransactionManager,
};

// Wallet
pub use crate::wallet::{Wallet, WalletManager};
