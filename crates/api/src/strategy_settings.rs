//! Meaning of the strategy settings, for the executor and for the simulations.

use crate::error::ApiError;
use crate::models::{
    CreateStrategyRequest, DEFAULT_SLIPPAGE_BPS, StrategyParameters, StrategyType,
};
use crate::state::ExecutionConfig;
use clmm_lp_execution::prelude::{DecisionConfig, ExecutorConfig, RebalanceRule};
use clmm_lp_optimization::prelude::StrategyChoice;
use clmm_lp_simulation::prelude::{
    RebalanceAction, RebalanceReason, RebalanceStrategy, StrategyContext,
};
use rust_decimal::Decimal;
use solana_sdk::pubkey::Pubkey;
use std::ops::RangeInclusive;

/// Seconds between evaluations.
const EVAL_INTERVAL: RangeInclusive<u64> = 10..=86_400;

/// Highest amount in USD.
const MAX_USD: Decimal = Decimal::from_parts(1_000_000_000, 0, 0, false, 0);

/// Longest name, as in the database.
const MAX_NAME_LEN: usize = 100;

impl CreateStrategyRequest {
    /// Checks the settings.
    ///
    /// # Errors
    /// Returns a validation error with the first problem.
    pub fn validate(&self) -> Result<(), ApiError> {
        if self.name.trim().is_empty() || self.name.chars().count() > MAX_NAME_LEN {
            return Err(ApiError::Validation(format!(
                "name must have between 1 and {MAX_NAME_LEN} characters"
            )));
        }
        if self.pool_address.parse::<Pubkey>().is_err() {
            return Err(ApiError::Validation("pool_address is not valid".into()));
        }
        self.parameters.validate(self.strategy_type)
    }

    /// Configuration of the executor.
    #[must_use]
    pub fn executor_config(
        &self,
        server_dry_run: bool,
        execution: &ExecutionConfig,
    ) -> ExecutorConfig {
        ExecutorConfig {
            eval_interval_secs: self.parameters.eval_interval_secs.unwrap_or(300),
            auto_execute: self.auto_execute,
            slippage_bps: DEFAULT_SLIPPAGE_BPS.min(execution.limits.max_slippage_bps),
            max_priority_fee_lamports: execution.max_priority_fee_lamports,
            // The server wide dry run always wins over the strategy setting
            dry_run: server_dry_run || self.dry_run,
            max_loss_usd: self.parameters.max_loss_usd,
            ..ExecutorConfig::default()
        }
    }

    /// Configuration of the decisions.
    #[must_use]
    pub fn decision_config(&self) -> DecisionConfig {
        let parameters = &self.parameters;
        let defaults = DecisionConfig::default();
        DecisionConfig {
            rule: match self.strategy_type {
                StrategyType::StaticRange => RebalanceRule::Never,
                StrategyType::Periodic => RebalanceRule::Periodic,
                StrategyType::Threshold => RebalanceRule::Threshold(parameters.threshold()),
                StrategyType::IlLimit => RebalanceRule::ILLimit(parameters.threshold()),
            },
            max_il: parameters.max_il(),
            min_rebalance_interval_hours: parameters.min_interval(),
            range_width_pct: parameters.range_width(),
            min_fees_to_collect: parameters
                .min_fees_to_collect_usd
                .unwrap_or(defaults.min_fees_to_collect),
            ..defaults
        }
    }
}

impl StrategyParameters {
    /// Checks the parameters for a strategy type.
    ///
    /// # Errors
    /// Returns a validation error with the first problem.
    pub fn validate(&self, strategy_type: StrategyType) -> Result<(), ApiError> {
        for (name, value) in [
            ("range_width_pct", self.range_width_pct),
            ("rebalance_threshold_pct", self.rebalance_threshold_pct),
            ("max_il_pct", self.max_il_pct),
        ] {
            if value.is_some_and(|v| v <= Decimal::ZERO || v > Decimal::ONE_HUNDRED) {
                return Err(ApiError::Validation(format!(
                    "{name} must be more than 0 and at most 100"
                )));
            }
        }
        for (name, value) in [
            ("max_loss_usd", self.max_loss_usd),
            ("min_fees_to_collect_usd", self.min_fees_to_collect_usd),
        ] {
            if value.is_some_and(|v| v <= Decimal::ZERO || v > MAX_USD) {
                return Err(ApiError::Validation(format!(
                    "{name} must be more than 0 and at most {MAX_USD}"
                )));
            }
        }
        if self
            .eval_interval_secs
            .is_some_and(|secs| !EVAL_INTERVAL.contains(&secs))
        {
            return Err(ApiError::Validation(format!(
                "eval_interval_secs must be between {} and {}",
                EVAL_INTERVAL.start(),
                EVAL_INTERVAL.end()
            )));
        }
        if strategy_type == StrategyType::Periodic && self.min_interval() == 0 {
            return Err(ApiError::Validation(
                "a periodic strategy needs a min_rebalance_interval_hours".into(),
            ));
        }
        if strategy_type == StrategyType::IlLimit
            && self.max_il().is_some_and(|max| max <= self.threshold())
        {
            return Err(ApiError::Validation(
                "max_il_pct must be more than rebalance_threshold_pct, or it always closes first"
                    .into(),
            ));
        }
        Ok(())
    }

    /// Strategy that does in a simulation, with steps of an hour, the same as
    /// the executor. `max_loss` is `max_loss_usd` in the unit of the simulation.
    #[must_use]
    pub fn simulated(
        &self,
        strategy_type: StrategyType,
        max_loss: Option<Decimal>,
    ) -> impl RebalanceStrategy + use<> {
        let threshold = self.threshold();
        let choice = match strategy_type {
            StrategyType::StaticRange => StrategyChoice::Static,
            StrategyType::Periodic => StrategyChoice::Periodic {
                interval: self.min_interval(),
            },
            StrategyType::Threshold => StrategyChoice::Threshold { threshold },
            StrategyType::IlLimit => StrategyChoice::ILLimit { max_il: threshold },
        };
        WithLimits {
            strategy: choice.build(self.range_width()),
            max_il: self.max_il(),
            max_loss,
            min_interval: self.min_interval(),
        }
    }

    fn range_width(&self) -> Decimal {
        fraction(self.range_width_pct.unwrap_or(Decimal::TEN))
    }

    fn threshold(&self) -> Decimal {
        fraction(self.rebalance_threshold_pct.unwrap_or(Decimal::from(5)))
    }

    fn max_il(&self) -> Option<Decimal> {
        self.max_il_pct.map(fraction)
    }

    fn min_interval(&self) -> u64 {
        self.min_rebalance_interval_hours.unwrap_or(24)
    }
}

fn fraction(percent: Decimal) -> Decimal {
    percent / Decimal::ONE_HUNDRED
}

/// Adds the limits that the executor applies to every type.
struct WithLimits {
    strategy: Box<dyn RebalanceStrategy>,
    max_il: Option<Decimal>,
    max_loss: Option<Decimal>,
    min_interval: u64,
}

impl RebalanceStrategy for WithLimits {
    fn evaluate(&self, context: &StrategyContext) -> RebalanceAction {
        let loss = -context.net_pnl;
        if self.max_loss.is_some_and(|max| loss >= max) {
            return RebalanceAction::Close {
                reason: RebalanceReason::MaxLoss { loss },
            };
        }
        let il_pct = context.current_il_pct;
        if self.max_il.is_some_and(|max| -il_pct > max) {
            return RebalanceAction::Close {
                reason: RebalanceReason::ILThreshold { il_pct },
            };
        }
        match self.strategy.evaluate(context) {
            RebalanceAction::Rebalance { .. }
                if context.steps_since_rebalance < self.min_interval =>
            {
                RebalanceAction::Hold
            }
            action => action,
        }
    }

    fn name(&self) -> &'static str {
        self.strategy.name()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use rust_decimal::prelude::FromPrimitive;

    pub(crate) fn settings(strategy_type: StrategyType) -> CreateStrategyRequest {
        CreateStrategyRequest {
            name: "Test".to_string(),
            description: None,
            pool_address: "Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE".to_string(),
            strategy_type,
            parameters: StrategyParameters::default(),
            auto_execute: false,
            dry_run: true,
        }
    }

    #[test]
    fn decimals_are_read_from_json_strings_and_numbers() {
        for value in ["\"7.5\"", "7.5"] {
            let json = format!(r#"{{"rebalance_threshold_pct": {value}, "max_il_pct": {value}}}"#);
            let mut settings = settings(StrategyType::Threshold);
            settings.parameters = serde_json::from_str(&json).unwrap();

            let config = settings.decision_config();

            let expected = Decimal::from_f64(0.075).unwrap();
            assert_eq!(config.rule, RebalanceRule::Threshold(expected));
            assert_eq!(config.max_il, Some(expected));
        }
    }

    #[test]
    fn the_server_dry_run_wins() {
        let mut settings = settings(StrategyType::StaticRange);
        settings.dry_run = false;
        let execution = ExecutionConfig::default();

        assert!(settings.executor_config(true, &execution).dry_run);
        assert!(!settings.executor_config(false, &execution).dry_run);
    }

    #[test]
    fn wrong_settings_are_rejected() {
        assert!(settings(StrategyType::Periodic).validate().is_ok());

        let mut no_name = settings(StrategyType::StaticRange);
        no_name.name = " ".to_string();
        let mut bad_pool = settings(StrategyType::StaticRange);
        bad_pool.pool_address = "pool".to_string();
        let mut too_wide = settings(StrategyType::Threshold);
        too_wide.parameters.range_width_pct = Some(Decimal::from(101));
        let mut no_interval = settings(StrategyType::Periodic);
        no_interval.parameters.min_rebalance_interval_hours = Some(0);
        let mut always_closes = settings(StrategyType::IlLimit);
        always_closes.parameters.max_il_pct = Some(Decimal::from(5));
        let mut no_loss = settings(StrategyType::StaticRange);
        no_loss.parameters.max_loss_usd = Some(Decimal::ZERO);
        let mut too_often = settings(StrategyType::StaticRange);
        too_often.parameters.eval_interval_secs = Some(1);

        for wrong in [
            no_name,
            bad_pool,
            too_wide,
            no_interval,
            always_closes,
            no_loss,
            too_often,
        ] {
            assert!(wrong.validate().is_err(), "{wrong:?}");
        }
    }
}
