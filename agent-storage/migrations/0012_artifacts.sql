-- Durable typed artifact records. Payload and descriptor are stored separately so
-- descriptor-only model context reads never load the artifact payload.
CREATE TABLE IF NOT EXISTS artifacts (
    id TEXT PRIMARY KEY NOT NULL,
    owner_id TEXT NOT NULL,
    scope_kind TEXT NOT NULL CHECK (scope_kind IN ('run', 'conversation')),
    scope_id TEXT NOT NULL,
    type_id TEXT NOT NULL,
    schema_version INTEGER NOT NULL CHECK (schema_version > 0),
    revision INTEGER NOT NULL CHECK (revision > 0),
    created_at TEXT NOT NULL,
    descriptor_json TEXT NOT NULL,
    artifact_json TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_artifacts_owner_scope
    ON artifacts(owner_id, scope_kind, scope_id);
