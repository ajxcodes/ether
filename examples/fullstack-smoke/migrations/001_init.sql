CREATE TABLE IF NOT EXISTS items (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

INSERT INTO items (id, name)
VALUES ('seed-item', 'fullstack-seed')
ON CONFLICT (id) DO NOTHING;

CREATE TABLE IF NOT EXISTS processed_jobs (
    job_id TEXT PRIMARY KEY,
    payload TEXT NOT NULL,
    processed_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

INSERT INTO items (id, name)
VALUES ('idempotency-check', 'ok')
ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name;
