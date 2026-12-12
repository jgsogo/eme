//! Durable per-user GitHub repository selections and EME access policy.

use crate::{ExternalConnectionId, UserId};
use rusqlite::{Connection, OptionalExtension, params};
use std::{path::Path, str::FromStr, sync::Arc};
use thiserror::Error;
use tokio::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHubRepositoryAccess {
    pub connection_id: ExternalConnectionId,
    pub installation_id: u64,
    pub repository_id: u64,
    pub repository_full_name: String,
    pub read_enabled: bool,
    pub write_enabled: bool,
}

#[derive(Debug, Error)]
pub enum GitHubRepositoryAccessError {
    #[error("repository access policy is invalid")]
    InvalidPolicy,
    #[error("repository was not selected")]
    NotFound,
    #[error("storage backend failed: {0}")]
    Backend(String),
}

#[derive(Clone)]
pub struct SqliteGitHubRepositoryStore {
    db: Arc<Mutex<Connection>>,
}

impl SqliteGitHubRepositoryStore {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, rusqlite::Error> {
        let db = Connection::open(path)?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.execute_batch("PRAGMA foreign_keys=ON;")?;
        db.execute_batch(include_str!(
            "../migrations/0005_github_repository_access.sql"
        ))?;
        Ok(Self {
            db: Arc::new(Mutex::new(db)),
        })
    }

    /// Replace the selected repositories for one installation atomically.
    /// Only repositories explicitly included in this list remain selected.
    pub async fn replace_selection(
        &self,
        owner: UserId,
        connection_id: ExternalConnectionId,
        installation_id: u64,
        repositories: Vec<GitHubRepositoryAccess>,
    ) -> Result<(), GitHubRepositoryAccessError> {
        if installation_id == 0
            || repositories.iter().any(|repo| {
                repo.connection_id != connection_id
                    || repo.installation_id != installation_id
                    || repo.repository_id == 0
                    || !valid_full_name(&repo.repository_full_name)
                    || (repo.write_enabled && !repo.read_enabled)
            })
        {
            return Err(GitHubRepositoryAccessError::InvalidPolicy);
        }
        let mut db = self.db.lock().await;
        let tx = db.transaction().map_err(backend)?;
        tx.execute(
            "DELETE FROM github_repository_access WHERE owner_id=?1 AND connection_id=?2 AND installation_id=?3",
            params![owner.to_string(), connection_id.to_string(), installation_id as i64],
        ).map_err(backend)?;
        let now = chrono::Utc::now().to_rfc3339();
        for repo in repositories {
            tx.execute(
                "INSERT INTO github_repository_access(owner_id,connection_id,installation_id,repository_id,repository_full_name,read_enabled,write_enabled,updated_at)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                params![
                    owner.to_string(),
                    connection_id.to_string(),
                    installation_id as i64,
                    repo.repository_id as i64,
                    repo.repository_full_name,
                    repo.read_enabled,
                    repo.write_enabled,
                    now
                ],
            ).map_err(backend)?;
        }
        tx.commit().map_err(backend)
    }

    pub async fn list_for_connection(
        &self,
        owner: UserId,
        connection_id: ExternalConnectionId,
    ) -> Result<Vec<GitHubRepositoryAccess>, GitHubRepositoryAccessError> {
        let db = self.db.lock().await;
        let mut statement = db.prepare(
            "SELECT installation_id,repository_id,repository_full_name,read_enabled,write_enabled
             FROM github_repository_access WHERE owner_id=?1 AND connection_id=?2
             ORDER BY repository_full_name COLLATE NOCASE"
        ).map_err(backend)?;
        let rows = statement
            .query_map(
                params![owner.to_string(), connection_id.to_string()],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, bool>(3)?,
                        row.get::<_, bool>(4)?,
                    ))
                },
            )
            .map_err(backend)?;
        rows.map(|row| {
            let (installation_id, repository_id, repository_full_name, read_enabled, write_enabled) = row.map_err(backend)?;
            Ok(GitHubRepositoryAccess {
                connection_id,
                installation_id: installation_id as u64,
                repository_id: repository_id as u64,
                repository_full_name,
                read_enabled,
                write_enabled,
            })
        }).collect()
    }

    pub async fn find_by_full_name(
        &self,
        owner: UserId,
        full_name: &str,
    ) -> Result<Vec<GitHubRepositoryAccess>, GitHubRepositoryAccessError> {
        let db = self.db.lock().await;
        let mut statement = db.prepare(
            "SELECT connection_id,installation_id,repository_id,repository_full_name,read_enabled,write_enabled
             FROM github_repository_access WHERE owner_id=?1 AND repository_full_name=?2 COLLATE NOCASE
             ORDER BY connection_id"
        ).map_err(backend)?;
        let rows = statement
            .query_map(params![owner.to_string(), full_name], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, bool>(4)?,
                    row.get::<_, bool>(5)?,
                ))
            })
            .map_err(backend)?;
        rows.map(|row| {
            let (
                connection,
                installation_id,
                repository_id,
                repository_full_name,
                read_enabled,
                write_enabled,
            ) = row.map_err(backend)?;
            Ok(GitHubRepositoryAccess {
                connection_id: ExternalConnectionId::from_str(&connection)
                    .map_err(|error| GitHubRepositoryAccessError::Backend(error.to_string()))?,
                installation_id: installation_id as u64,
                repository_id: repository_id as u64,
                repository_full_name,
                read_enabled,
                write_enabled,
            })
        })
        .collect()
    }

    pub async fn remove_connection(
        &self,
        owner: UserId,
        connection_id: ExternalConnectionId,
    ) -> Result<(), GitHubRepositoryAccessError> {
        self.db
            .lock()
            .await
            .execute(
                "DELETE FROM github_repository_access WHERE owner_id=?1 AND connection_id=?2",
                params![owner.to_string(), connection_id.to_string()],
            )
            .map_err(backend)?;
        Ok(())
    }

    pub async fn update_access(
        &self,
        owner: UserId,
        connection_id: ExternalConnectionId,
        repository_id: u64,
        read_enabled: bool,
        write_enabled: bool,
    ) -> Result<(), GitHubRepositoryAccessError> {
        if repository_id == 0 || (write_enabled && !read_enabled) {
            return Err(GitHubRepositoryAccessError::InvalidPolicy);
        }
        let changed = self
            .db
            .lock()
            .await
            .execute(
                "UPDATE github_repository_access SET read_enabled=?1,write_enabled=?2,updated_at=?3
             WHERE owner_id=?4 AND connection_id=?5 AND repository_id=?6",
                params![
                    read_enabled,
                    write_enabled,
                    chrono::Utc::now().to_rfc3339(),
                    owner.to_string(),
                    connection_id.to_string(),
                    repository_id as i64
                ],
            )
            .map_err(backend)?;
        if changed == 0 {
            Err(GitHubRepositoryAccessError::NotFound)
        } else {
            Ok(())
        }
    }
}

fn valid_full_name(value: &str) -> bool {
    let mut parts = value.split('/');
    matches!((parts.next(), parts.next(), parts.next()),
        (Some(owner), Some(repo), None)
            if !owner.is_empty()
                && !repo.is_empty()
                && owner.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && repo.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.-".contains(&b)))
}

fn backend(error: rusqlite::Error) -> GitHubRepositoryAccessError {
    GitHubRepositoryAccessError::Backend(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ExternalConnectionId, UserId};

    fn database_path() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("eme-github-policy-{}.sqlite", uuid::Uuid::new_v4()))
    }

    #[tokio::test]
    async fn selections_are_isolated_by_user_and_connection_and_can_be_updated() {
        let path = database_path();
        let store = SqliteGitHubRepositoryStore::open(&path).unwrap();
        let owner = UserId::new();
        let connection = ExternalConnectionId::new();
        store
            .replace_selection(
                owner,
                connection,
                42,
                vec![GitHubRepositoryAccess {
                    connection_id: connection,
                    installation_id: 42,
                    repository_id: 1001,
                    repository_full_name: "octo/hello-world".into(),
                    read_enabled: true,
                    write_enabled: false,
                }],
            )
            .await
            .unwrap();

        let selected = store
            .find_by_full_name(owner, "OCTO/HELLO-WORLD")
            .await
            .unwrap();
        assert_eq!(selected.len(), 1);
        assert!(selected[0].read_enabled);
        assert!(!selected[0].write_enabled);

        store
            .update_access(owner, connection, 1001, true, true)
            .await
            .unwrap();
        let updated = store.list_for_connection(owner, connection).await.unwrap();
        assert_eq!(updated.len(), 1);
        assert!(updated[0].write_enabled);

        let other_user = store
            .find_by_full_name(UserId::new(), "octo/hello-world")
            .await
            .unwrap();
        assert!(other_user.is_empty());
        store.remove_connection(owner, connection).await.unwrap();
        assert!(
            store
                .find_by_full_name(owner, "octo/hello-world")
                .await
                .unwrap()
                .is_empty()
        );

        drop(store);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn write_access_requires_read_access() {
        let path = database_path();
        let store = SqliteGitHubRepositoryStore::open(&path).unwrap();
        let owner = UserId::new();
        let connection = ExternalConnectionId::new();
        let result = store
            .replace_selection(
                owner,
                connection,
                42,
                vec![GitHubRepositoryAccess {
                    connection_id: connection,
                    installation_id: 42,
                    repository_id: 1001,
                    repository_full_name: "octo/hello-world".into(),
                    read_enabled: false,
                    write_enabled: true,
                }],
            )
            .await;
        assert!(matches!(
            result,
            Err(GitHubRepositoryAccessError::InvalidPolicy)
        ));
        drop(store);
        let _ = std::fs::remove_file(path);
    }
}
