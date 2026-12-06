-- Read-only artifact grants for a recipient conversation. Grants never extend
-- the source artifact's own expiry and are removed with either lifecycle.
CREATE TABLE IF NOT EXISTS artifact_delegations (
    owner_id TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    recipient_conversation_id TEXT NOT NULL,
    created_at TEXT NOT NULL,
    expires_at TEXT,
    PRIMARY KEY (owner_id, artifact_id, recipient_conversation_id)
);

CREATE INDEX IF NOT EXISTS idx_artifact_delegations_recipient
    ON artifact_delegations(owner_id, recipient_conversation_id);
