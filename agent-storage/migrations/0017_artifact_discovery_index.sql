-- Cover the deterministic owner/scope keyset order used by artifact discovery.
CREATE INDEX IF NOT EXISTS idx_artifacts_scope_created_id
    ON artifacts(owner_id, scope_kind, scope_id, created_at DESC, id DESC);

-- Speed up the delegated-artifact membership check for a recipient conversation.
CREATE INDEX IF NOT EXISTS idx_artifact_delegations_recipient_artifact
    ON artifact_delegations(owner_id, recipient_conversation_id, artifact_id);
