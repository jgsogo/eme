-- Durable principal ownership for conversation-less API runs.
CREATE TABLE IF NOT EXISTS run_owners (
    run_id TEXT PRIMARY KEY REFERENCES runs(id) ON DELETE CASCADE,
    user_id TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_run_owners_user_id ON run_owners(user_id);
