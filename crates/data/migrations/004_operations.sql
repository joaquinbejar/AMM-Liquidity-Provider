-- Migration: 004_operations
-- Changes of positions, saved after each step to continue them after a restart

CREATE TABLE IF NOT EXISTS operations (
    id UUID PRIMARY KEY,
    kind VARCHAR(20) NOT NULL,
    status VARCHAR(20) NOT NULL,
    pool_address VARCHAR(64) NOT NULL,
    position_address VARCHAR(64),
    new_position_address VARCHAR(64),
    fee_lamports BIGINT NOT NULL,
    -- Number of changes: a replica cannot overwrite the work of another one
    version BIGINT NOT NULL,
    state JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

-- Two operations must never change the same position
CREATE UNIQUE INDEX IF NOT EXISTS idx_operations_one_running_per_position
    ON operations(position_address) WHERE status = 'running';

CREATE INDEX IF NOT EXISTS idx_operations_created_at ON operations(created_at DESC);
CREATE INDEX IF NOT EXISTS idx_operations_pool ON operations(pool_address);
CREATE INDEX IF NOT EXISTS idx_operations_new_position ON operations(new_position_address);
