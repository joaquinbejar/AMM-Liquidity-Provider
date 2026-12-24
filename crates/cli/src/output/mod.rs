//! Reports of the CLI and their formats.

mod document;
mod reports;

pub use document::{Document, Section, write_report};
pub use reports::{BacktestReport, OptimizationReport, RangeRow, StrategyRow};
