-- Migration: 003_api_state
-- State of the API that must survive restarts and be shared by its replicas

-- Strategies are linked to a pool by its address: the pools table is only
-- filled by the CLI
ALTER TABLE strategies ADD COLUMN IF NOT EXISTS pool_address VARCHAR(64) NOT NULL DEFAULT '';

-- Two strategies must never manage the same positions
CREATE UNIQUE INDEX IF NOT EXISTS idx_strategies_one_active_per_pool
    ON strategies(pool_address) WHERE is_active;

-- Where the PnL of each position starts. The chain does not store it
CREATE TABLE IF NOT EXISTS position_baselines (
    position_address VARCHAR(64) PRIMARY KEY,
    baseline JSONB NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
