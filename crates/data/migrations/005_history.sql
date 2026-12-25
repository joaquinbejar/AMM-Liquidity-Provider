-- Migration: 005_history
-- What the strategies made and decided, and the liquidity that the pools had

-- PnL that the pool had when the strategy was started. It is not known until its
-- first evaluation
ALTER TABLE strategies ADD COLUMN IF NOT EXISTS pnl_start NUMERIC;
-- Whose positions it counts: a wallet, or every one in dry run
ALTER TABLE strategies ADD COLUMN IF NOT EXISTS pnl_scope VARCHAR(64);

-- PnL of the positions that were closed, or whose liquidity changed
CREATE TABLE IF NOT EXISTS position_results (
    position_address VARCHAR(64) NOT NULL,
    since TIMESTAMPTZ NOT NULL,
    pool_address VARCHAR(64) NOT NULL,
    until TIMESTAMPTZ NOT NULL,
    result JSONB NOT NULL,
    PRIMARY KEY (position_address, since)
);
CREATE INDEX IF NOT EXISTS idx_position_results_pool ON position_results(pool_address, until DESC);

-- A decision repeated in a row is a single record
CREATE TABLE IF NOT EXISTS strategy_decisions (
    id UUID PRIMARY KEY,
    strategy_id UUID NOT NULL REFERENCES strategies(id) ON DELETE CASCADE,
    last_at TIMESTAMPTZ NOT NULL,
    decision JSONB NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_strategy_decisions ON strategy_decisions(strategy_id, last_at DESC);

-- Active liquidity of the pools, once per hour: there is no public history of it
CREATE TABLE IF NOT EXISTS pool_liquidity (
    pool_address VARCHAR(64) NOT NULL,
    hour TIMESTAMPTZ NOT NULL,
    liquidity NUMERIC(40, 0) NOT NULL,
    PRIMARY KEY (pool_address, hour)
);
