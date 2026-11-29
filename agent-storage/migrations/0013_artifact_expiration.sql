-- Add an optional expiry deadline to each immutable artifact.
ALTER TABLE artifacts ADD COLUMN expires_at TEXT;

CREATE INDEX IF NOT EXISTS idx_artifacts_expires_at
    ON artifacts(expires_at)
    WHERE expires_at IS NOT NULL;
