CREATE TABLE IF NOT EXISTS github_repository_access (
    owner_id TEXT NOT NULL,
    connection_id TEXT NOT NULL,
    installation_id INTEGER NOT NULL CHECK (installation_id > 0),
    repository_id INTEGER NOT NULL CHECK (repository_id > 0),
    repository_full_name TEXT NOT NULL COLLATE NOCASE,
    read_enabled INTEGER NOT NULL DEFAULT 0 CHECK (read_enabled IN (0, 1)),
    write_enabled INTEGER NOT NULL DEFAULT 0 CHECK (write_enabled IN (0, 1)),
    updated_at TEXT NOT NULL,
    PRIMARY KEY (owner_id, connection_id, repository_id),
    CHECK (write_enabled = 0 OR read_enabled = 1)
);
CREATE INDEX IF NOT EXISTS github_repository_access_lookup
    ON github_repository_access(owner_id, repository_full_name COLLATE NOCASE);
