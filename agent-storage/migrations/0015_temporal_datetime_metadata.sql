-- Track one-time payload migrations for the dedicated artifact database.
CREATE TABLE IF NOT EXISTS artifact_migrations (
    migration_id TEXT PRIMARY KEY NOT NULL,
    applied_at TEXT NOT NULL
);
