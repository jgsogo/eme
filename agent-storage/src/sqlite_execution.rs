//! SQLite implementation of durable run, event, usage, pricing, and conversation contracts.

#[cfg(test)]
mod ownership_tests;
#[cfg(test)]
mod usage_tests;

use std::{path::Path, str::FromStr, sync::Arc};

use agent_metering::{ModelPricing, UsageRecord};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::{
    ConversationMessageStore, RunEventStore, RunStore, StorageError, StoredMessage, StoredRun,
    StoredRunEvent, TaskRunStore, UsageStore,
};

#[derive(Clone)]
pub struct SqliteExecutionStore {
    connection: Arc<Mutex<Connection>>,
}

impl SqliteExecutionStore {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        let connection = Connection::open(path).map_err(backend)?;
        connection
            .busy_timeout(std::time::Duration::from_secs(5))
            .map_err(backend)?;
        connection
            .execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL;")
            .map_err(backend)?;
        connection
            .execute_batch(include_str!("../migrations/0006_conversations.sql"))
            .map_err(backend)?;
        connection
            .execute_batch(include_str!("../migrations/0007_run_history.sql"))
            .map_err(backend)?;
        connection
            .execute_batch(include_str!("../migrations/0008_usage_metering.sql"))
            .map_err(backend)?;
        connection
            .execute_batch(include_str!("../migrations/0009_task_run_history.sql"))
            .map_err(backend)?;
        connection
            .execute_batch(include_str!("../migrations/0010_one_shot_run_owners.sql"))
            .map_err(backend)?;
        connection
            .execute_batch(include_str!(
                "../migrations/0011_run_history_pagination.sql"
            ))
            .map_err(backend)?;
        connection
            .execute_batch(include_str!("../migrations/0014_execution_checkpoints.sql"))
            .map_err(backend)?;
        connection
            .execute_batch(include_str!("../migrations/0015_run_owners.sql"))
            .map_err(backend)?;
        ensure_message_column(
            &connection,
            "run_id",
            "ALTER TABLE conversation_messages ADD COLUMN run_id TEXT REFERENCES runs(id)",
        )?;
        ensure_message_column(
            &connection,
            "created_at",
            "ALTER TABLE conversation_messages ADD COLUMN created_at TEXT NOT NULL DEFAULT ''",
        )?;
        Ok(Self {
            connection: Arc::new(Mutex::new(connection)),
        })
    }

    /// Associates a one-shot run with the authenticated user who submitted it.
    ///
    /// The association is stored separately from conversations because the
    /// temporary conversation is deleted after the one-shot reaches a terminal
    /// state. Repeating the same association is safe; changing its owner is not.
    pub async fn associate_one_shot_run(
        &self,
        run_id: Uuid,
        owner: &str,
    ) -> Result<(), StorageError> {
        let connection = self.connection.lock().await;
        let existing: Option<String> = connection
            .query_row(
                "SELECT owner FROM one_shot_run_owners WHERE run_id = ?1",
                [run_id.to_string()],
                |row| row.get(0),
            )
            .optional()
            .map_err(backend)?;
        if let Some(existing) = existing {
            return if existing == owner {
                Ok(())
            } else {
                Err(StorageError::InvalidAssociation(format!(
                    "one-shot run {run_id} already belongs to another owner"
                )))
            };
        }

        connection
            .execute(
                "INSERT INTO one_shot_run_owners(run_id, owner) VALUES (?1, ?2)",
                params![run_id.to_string(), owner],
            )
            .map_err(backend)?;
        Ok(())
    }

    /// Associates a conversation-less API run with its authenticated EME user.
    /// Repeating the same association is safe; changing its owner is rejected.
    pub async fn associate_run_owner(
        &self,
        run_id: Uuid,
        user_id: &str,
    ) -> Result<(), StorageError> {
        let connection = self.connection.lock().await;
        let existing: Option<String> = connection
            .query_row(
                "SELECT user_id FROM run_owners WHERE run_id = ?1",
                [run_id.to_string()],
                |row| row.get(0),
            )
            .optional()
            .map_err(backend)?;
        if let Some(existing) = existing {
            return if existing == user_id {
                Ok(())
            } else {
                Err(StorageError::InvalidAssociation(format!(
                    "run {run_id} already belongs to another user"
                )))
            };
        }
        let exists: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM runs WHERE id = ?1)",
                [run_id.to_string()],
                |row| row.get(0),
            )
            .map_err(backend)?;
        if !exists {
            return Err(StorageError::NotFound(format!("run {run_id}")));
        }
        connection
            .execute(
                "INSERT INTO run_owners(run_id, user_id) VALUES (?1, ?2)",
                params![run_id.to_string(), user_id],
            )
            .map_err(backend)?;
        Ok(())
    }

    /// Returns durable principal ownership for conversation-less API runs.
    pub async fn list_run_owners(&self) -> Result<Vec<(Uuid, String)>, StorageError> {
        let connection = self.connection.lock().await;
        let mut statement = connection
            .prepare("SELECT run_id, user_id FROM run_owners ORDER BY run_id")
            .map_err(backend)?;
        let rows = statement
            .query_map([], |row| {
                let run_id: String = row.get(0)?;
                let user_id: String = row.get(1)?;
                Ok((run_id, user_id))
            })
            .map_err(backend)?;
        rows.map(|row| {
            let (run_id, user_id) = row.map_err(backend)?;
            let run_id = Uuid::parse_str(&run_id)
                .map_err(|error| StorageError::Backend(error.to_string()))?;
            Ok((run_id, user_id))
        })
        .collect()
    }

    /// Returns persisted one-shot ownership associations for startup recovery.
    pub async fn list_one_shot_run_owners(&self) -> Result<Vec<(String, String)>, StorageError> {
        let connection = self.connection.lock().await;
        let mut statement = connection
            .prepare("SELECT run_id, owner FROM one_shot_run_owners ORDER BY run_id")
            .map_err(backend)?;
        let rows = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(backend)?;
        rows.map(|row| row.map_err(backend)).collect()
    }
}

fn backend(error: rusqlite::Error) -> StorageError {
    StorageError::Backend(error.to_string())
}

fn parse_time(value: &str) -> Result<DateTime<Utc>, StorageError> {
    DateTime::parse_from_rfc3339(value)
        .map(|time| time.with_timezone(&Utc))
        .map_err(|error| StorageError::Backend(error.to_string()))
}

fn ensure_message_column(
    connection: &Connection,
    column: &str,
    alter: &str,
) -> Result<(), StorageError> {
    let mut statement = connection
        .prepare("PRAGMA table_info(conversation_messages)")
        .map_err(backend)?;
    let columns = statement
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(backend)?;
    for existing in columns {
        if existing.map_err(backend)? == column {
            return Ok(());
        }
    }
    drop(statement);
    connection.execute(alter, []).map_err(backend)?;
    Ok(())
}

#[async_trait]
impl RunStore for SqliteExecutionStore {
    async fn insert_run(&self, run: StoredRun) -> Result<(), StorageError> {
        let connection = self.connection.lock().await;
        let json = serde_json::to_string(&run)
            .map_err(|error| StorageError::Backend(error.to_string()))?;
        connection.execute(
            "INSERT INTO runs(id, conversation_id, created_at, run_json) VALUES (?1, ?2, ?3, ?4)",
            params![run.id.to_string(), run.conversation_id.map(|id| id.to_string()), run.created_at.to_rfc3339(), json],
        ).map_err(|error| match error {
            rusqlite::Error::SqliteFailure(code, _) if code.code == rusqlite::ErrorCode::ConstraintViolation =>
                StorageError::AlreadyExists(format!("run {}", run.id)),
            other => backend(other),
        })?;
        Ok(())
    }

    async fn update_run(&self, run: StoredRun) -> Result<(), StorageError> {
        let connection = self.connection.lock().await;
        let json = serde_json::to_string(&run)
            .map_err(|error| StorageError::Backend(error.to_string()))?;
        let changed = connection.execute(
            "UPDATE runs SET conversation_id = ?1, created_at = ?2, run_json = ?3 WHERE id = ?4",
            params![run.conversation_id.map(|id| id.to_string()), run.created_at.to_rfc3339(), json, run.id.to_string()],
        ).map_err(backend)?;
        if changed == 0 {
            return Err(StorageError::NotFound(format!("run {}", run.id)));
        }
        Ok(())
    }

    async fn get_run(&self, id: Uuid) -> Result<Option<StoredRun>, StorageError> {
        let connection = self.connection.lock().await;
        let json: Option<String> = connection
            .query_row(
                "SELECT run_json FROM runs WHERE id = ?1",
                [id.to_string()],
                |row| row.get(0),
            )
            .optional()
            .map_err(backend)?;
        json.map(|json| {
            serde_json::from_str(&json).map_err(|error| StorageError::Backend(error.to_string()))
        })
        .transpose()
    }

    async fn list_runs(
        &self,
        conversation_id: Option<Uuid>,
    ) -> Result<Vec<StoredRun>, StorageError> {
        let connection = self.connection.lock().await;
        let mut statement = connection.prepare(
            "SELECT run_json FROM runs WHERE (?1 IS NULL OR conversation_id = ?1) ORDER BY created_at DESC, id DESC"
        ).map_err(backend)?;
        let rows = statement
            .query_map([conversation_id.map(|id| id.to_string())], |row| {
                row.get::<_, String>(0)
            })
            .map_err(backend)?;
        rows.map(|row| {
            let json = row.map_err(backend)?;
            serde_json::from_str(&json).map_err(|error| StorageError::Backend(error.to_string()))
        })
        .collect()
    }
}

#[async_trait]
impl RunEventStore for SqliteExecutionStore {
    async fn append_event(&self, event: StoredRunEvent) -> Result<(), StorageError> {
        let connection = self.connection.lock().await;
        let exists: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM runs WHERE id = ?1)",
                [event.run_id.to_string()],
                |row| row.get(0),
            )
            .map_err(backend)?;
        if !exists {
            return Err(StorageError::NotFound(format!("run {}", event.run_id)));
        }
        let count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM run_events WHERE run_id = ?1",
                [event.run_id.to_string()],
                |row| row.get(0),
            )
            .map_err(backend)?;
        let expected =
            u64::try_from(count).map_err(|error| StorageError::Backend(error.to_string()))?;
        if event.sequence < expected {
            return Err(StorageError::DuplicateSequence {
                stream: format!("run {}", event.run_id),
                sequence: event.sequence,
            });
        }
        if event.sequence > expected {
            return Err(StorageError::OutOfOrderSequence {
                stream: format!("run {}", event.run_id),
                expected,
                actual: event.sequence,
            });
        }
        let json = serde_json::to_string(&event)
            .map_err(|error| StorageError::Backend(error.to_string()))?;
        connection.execute(
            "INSERT INTO run_events(run_id, sequence, occurred_at, event_json) VALUES (?1, ?2, ?3, ?4)",
            params![event.run_id.to_string(), event.sequence as i64, event.occurred_at.to_rfc3339(), json],
        ).map_err(backend)?;
        Ok(())
    }

    async fn list_events(
        &self,
        run_id: Uuid,
        after_sequence: Option<u64>,
    ) -> Result<Vec<StoredRunEvent>, StorageError> {
        let connection = self.connection.lock().await;
        let exists: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM runs WHERE id = ?1)",
                [run_id.to_string()],
                |row| row.get(0),
            )
            .map_err(backend)?;
        if !exists {
            return Err(StorageError::NotFound(format!("run {run_id}")));
        }
        let mut statement = connection.prepare(
            "SELECT event_json FROM run_events WHERE run_id = ?1 AND (?2 IS NULL OR sequence > ?2) ORDER BY sequence"
        ).map_err(backend)?;
        let rows = statement
            .query_map(
                params![run_id.to_string(), after_sequence.map(|value| value as i64)],
                |row| row.get::<_, String>(0),
            )
            .map_err(backend)?;
        rows.map(|row| {
            let json = row.map_err(backend)?;
            serde_json::from_str(&json).map_err(|error| StorageError::Backend(error.to_string()))
        })
        .collect()
    }
}

#[async_trait]
impl TaskRunStore for SqliteExecutionStore {
    async fn associate_task_run(&self, task_id: Uuid, run_id: Uuid) -> Result<(), StorageError> {
        let connection = self.connection.lock().await;
        let exists: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM runs WHERE id = ?1)",
                [run_id.to_string()],
                |row| row.get(0),
            )
            .map_err(backend)?;
        if !exists {
            return Err(StorageError::NotFound(format!("run {run_id}")));
        }
        let existing: Option<String> = connection
            .query_row(
                "SELECT task_id FROM task_runs WHERE run_id = ?1",
                [run_id.to_string()],
                |row| row.get(0),
            )
            .optional()
            .map_err(backend)?;
        if let Some(existing) = existing {
            return if existing == task_id.to_string() {
                Ok(())
            } else {
                Err(StorageError::InvalidAssociation(format!(
                    "run {run_id} is already associated with task {existing}"
                )))
            };
        }
        connection
            .execute(
                "INSERT INTO task_runs(task_id, run_id) VALUES (?1, ?2)",
                params![task_id.to_string(), run_id.to_string()],
            )
            .map_err(backend)?;
        Ok(())
    }

    async fn list_task_runs(&self, task_id: Uuid) -> Result<Vec<StoredRun>, StorageError> {
        let connection = self.connection.lock().await;
        let mut statement = connection.prepare(
            "SELECT runs.run_json FROM runs INNER JOIN task_runs ON task_runs.run_id = runs.id WHERE task_runs.task_id = ?1 ORDER BY runs.created_at DESC, runs.id DESC"
        ).map_err(backend)?;
        let rows = statement
            .query_map([task_id.to_string()], |row| row.get::<_, String>(0))
            .map_err(backend)?;
        rows.map(|row| {
            let json = row.map_err(backend)?;
            serde_json::from_str(&json).map_err(|error| StorageError::Backend(error.to_string()))
        })
        .collect()
    }
}

#[async_trait]
impl UsageStore for SqliteExecutionStore {
    async fn append_usage(&self, record: UsageRecord) -> Result<(), StorageError> {
        let connection = self.connection.lock().await;
        let id = record.invocation_id.to_string();
        let json = serde_json::to_string(&record)
            .map_err(|error| StorageError::Backend(error.to_string()))?;
        let existing: Option<String> = connection
            .query_row(
                "SELECT record_json FROM model_usage_records WHERE invocation_id = ?1",
                [&id],
                |row| row.get(0),
            )
            .optional()
            .map_err(backend)?;
        if let Some(existing) = existing {
            return if existing == json {
                Ok(())
            } else {
                Err(StorageError::AlreadyExists(format!(
                    "usage invocation {id}"
                )))
            };
        }
        connection.execute(
            "INSERT INTO model_usage_records(invocation_id, run_id, provider, model, principal_id, occurred_at, record_json) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![id, record.run_id.to_string(), record.provider, record.model, record.principal_id, record.occurred_at.to_rfc3339(), json],
        ).map_err(backend)?;
        Ok(())
    }

    async fn list_usage(&self, run_id: Option<Uuid>) -> Result<Vec<UsageRecord>, StorageError> {
        let connection = self.connection.lock().await;
        let mut statement = connection.prepare(
            "SELECT record_json FROM model_usage_records WHERE (?1 IS NULL OR run_id = ?1) ORDER BY occurred_at, invocation_id"
        ).map_err(backend)?;
        let rows = statement
            .query_map([run_id.map(|id| id.to_string())], |row| {
                row.get::<_, String>(0)
            })
            .map_err(backend)?;
        rows.map(|row| {
            let json = row.map_err(backend)?;
            serde_json::from_str(&json).map_err(|error| StorageError::Backend(error.to_string()))
        })
        .collect()
    }

    async fn insert_pricing(&self, pricing: ModelPricing) -> Result<(), StorageError> {
        pricing
            .validate()
            .map_err(|error| StorageError::Backend(error.to_string()))?;
        let connection = self.connection.lock().await;
        let mut statement = connection
            .prepare("SELECT pricing_json FROM model_pricing WHERE provider = ?1 AND model = ?2")
            .map_err(backend)?;
        let rows = statement
            .query_map(params![pricing.provider, pricing.model], |row| {
                row.get::<_, String>(0)
            })
            .map_err(backend)?;
        for row in rows {
            let json = row.map_err(backend)?;
            let existing: ModelPricing = serde_json::from_str(&json)
                .map_err(|error| StorageError::Backend(error.to_string()))?;
            if existing.overlaps(&pricing) {
                return Err(StorageError::AlreadyExists(format!(
                    "pricing period overlaps existing version {} for {}:{}",
                    existing.version, pricing.provider, pricing.model
                )));
            }
        }
        drop(statement);
        let json = serde_json::to_string(&pricing)
            .map_err(|error| StorageError::Backend(error.to_string()))?;
        connection.execute(
            "INSERT INTO model_pricing(provider, model, version, effective_from, effective_until, pricing_json) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![pricing.provider, pricing.model, pricing.version, pricing.effective_from.to_rfc3339(), pricing.effective_until.map(|time| time.to_rfc3339()), json],
        ).map_err(|error| match error {
            rusqlite::Error::SqliteFailure(code, _) if code.code == rusqlite::ErrorCode::ConstraintViolation =>
                StorageError::AlreadyExists(format!("pricing {}:{}:{}", pricing.provider, pricing.model, pricing.version)),
            other => backend(other),
        })?;
        Ok(())
    }

    async fn get_pricing(
        &self,
        provider: &str,
        model: &str,
        version: &str,
    ) -> Result<Option<ModelPricing>, StorageError> {
        let connection = self.connection.lock().await;
        let json: Option<String> = connection.query_row(
            "SELECT pricing_json FROM model_pricing WHERE provider = ?1 AND model = ?2 AND version = ?3",
            params![provider, model, version], |row| row.get(0),
        ).optional().map_err(backend)?;
        json.map(|json| {
            serde_json::from_str(&json).map_err(|error| StorageError::Backend(error.to_string()))
        })
        .transpose()
    }

    async fn list_pricing(
        &self,
        provider: &str,
        model: &str,
    ) -> Result<Vec<ModelPricing>, StorageError> {
        let connection = self.connection.lock().await;
        let mut statement = connection.prepare(
            "SELECT pricing_json FROM model_pricing WHERE provider = ?1 AND model = ?2 ORDER BY effective_from, version"
        ).map_err(backend)?;
        let rows = statement
            .query_map(params![provider, model], |row| row.get::<_, String>(0))
            .map_err(backend)?;
        rows.map(|row| {
            let json = row.map_err(backend)?;
            serde_json::from_str(&json).map_err(|error| StorageError::Backend(error.to_string()))
        })
        .collect()
    }

    async fn list_all_pricing(&self) -> Result<Vec<ModelPricing>, StorageError> {
        let connection = self.connection.lock().await;
        let mut statement = connection.prepare(
            "SELECT pricing_json FROM model_pricing ORDER BY provider, model, effective_from, version"
        ).map_err(backend)?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(backend)?;
        rows.map(|row| {
            let json = row.map_err(backend)?;
            serde_json::from_str(&json).map_err(|error| StorageError::Backend(error.to_string()))
        })
        .collect()
    }
}

#[async_trait]
impl ConversationMessageStore for SqliteExecutionStore {
    async fn append_message(&self, message: StoredMessage) -> Result<(), StorageError> {
        let connection = self.connection.lock().await;
        let conversation_exists: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM conversations WHERE id = ?1)",
                [message.conversation_id.to_string()],
                |row| row.get(0),
            )
            .map_err(backend)?;
        if !conversation_exists {
            return Err(StorageError::NotFound(format!(
                "conversation {}",
                message.conversation_id
            )));
        }
        if let Some(run_id) = message.run_id {
            let run_conversation: Option<String> = connection
                .query_row(
                    "SELECT conversation_id FROM runs WHERE id = ?1",
                    [run_id.to_string()],
                    |row| row.get(0),
                )
                .optional()
                .map_err(backend)?;
            match run_conversation {
                None => return Err(StorageError::NotFound(format!("run {run_id}"))),
                Some(id) if id != message.conversation_id.to_string() => {
                    return Err(StorageError::InvalidAssociation(format!(
                        "run {run_id} does not belong to conversation {}",
                        message.conversation_id
                    )));
                }
                _ => {}
            }
        }
        let count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM conversation_messages WHERE conversation_id = ?1",
                [message.conversation_id.to_string()],
                |row| row.get(0),
            )
            .map_err(backend)?;
        let expected =
            u64::try_from(count).map_err(|error| StorageError::Backend(error.to_string()))?;
        if message.sequence < expected {
            return Err(StorageError::DuplicateSequence {
                stream: format!("conversation {}", message.conversation_id),
                sequence: message.sequence,
            });
        }
        if message.sequence > expected {
            return Err(StorageError::OutOfOrderSequence {
                stream: format!("conversation {}", message.conversation_id),
                expected,
                actual: message.sequence,
            });
        }
        let json = serde_json::to_string(&message.message)
            .map_err(|error| StorageError::Backend(error.to_string()))?;
        connection.execute(
            "INSERT INTO conversation_messages(conversation_id, sequence, message_json, run_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![message.conversation_id.to_string(), message.sequence as i64, json, message.run_id.map(|id| id.to_string()), message.created_at.to_rfc3339()],
        ).map_err(backend)?;
        Ok(())
    }

    async fn list_messages(
        &self,
        conversation_id: Uuid,
    ) -> Result<Vec<StoredMessage>, StorageError> {
        let connection = self.connection.lock().await;
        let conversation_created: Option<String> = connection
            .query_row(
                "SELECT created_at FROM conversations WHERE id = ?1",
                [conversation_id.to_string()],
                |row| row.get(0),
            )
            .optional()
            .map_err(backend)?;
        let Some(conversation_created) = conversation_created else {
            return Err(StorageError::NotFound(format!(
                "conversation {conversation_id}"
            )));
        };
        let mut statement = connection.prepare(
            "SELECT sequence, run_id, message_json, created_at FROM conversation_messages WHERE conversation_id = ?1 ORDER BY sequence"
        ).map_err(backend)?;
        let rows = statement
            .query_map([conversation_id.to_string()], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .map_err(backend)?;
        rows.map(|row| {
            let (sequence, run_id, json, created_at) = row.map_err(backend)?;
            let run_id = run_id
                .map(|value| {
                    Uuid::from_str(&value).map_err(|error| StorageError::Backend(error.to_string()))
                })
                .transpose()?;
            let message = serde_json::from_str(&json)
                .map_err(|error| StorageError::Backend(error.to_string()))?;
            let created_at = if created_at.is_empty() {
                parse_time(&conversation_created)?
            } else {
                parse_time(&created_at)?
            };
            Ok(StoredMessage {
                conversation_id,
                run_id,
                sequence: sequence as u64,
                message,
                created_at,
            })
        })
        .collect()
    }
}

#[async_trait]
impl crate::CheckpointStore for SqliteExecutionStore {
    async fn save_checkpoint(
        &self,
        checkpoint: crate::ExecutionCheckpoint,
    ) -> Result<(), StorageError> {
        checkpoint.validate().map_err(StorageError::Backend)?;
        let payload = serde_json::to_string(&checkpoint.payload)
            .map_err(|error| StorageError::Backend(error.to_string()))?;
        let connection = self.connection.lock().await;
        let existing: Option<(i64, String)> = connection
            .query_row(
                "SELECT revision, payload_json FROM execution_checkpoints WHERE run_id = ?1",
                [checkpoint.run_id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(backend)?;

        if let Some((revision, existing_payload)) = existing {
            if checkpoint.revision < revision as u64 {
                return Err(StorageError::InvalidAssociation(format!(
                    "checkpoint revision regression for run {}",
                    checkpoint.run_id
                )));
            }
            if checkpoint.revision == revision as u64 {
                return if existing_payload == payload {
                    Ok(())
                } else {
                    Err(StorageError::AlreadyExists(format!(
                        "conflicting checkpoint revision {} for run {}",
                        revision, checkpoint.run_id
                    )))
                };
            }
        }

        connection
            .execute(
                "INSERT INTO execution_checkpoints (run_id, revision, schema_version, boundary, payload_json, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT(run_id) DO UPDATE SET revision=excluded.revision, schema_version=excluded.schema_version, boundary=excluded.boundary, payload_json=excluded.payload_json, created_at=excluded.created_at WHERE excluded.revision > execution_checkpoints.revision",
                params![
                    checkpoint.run_id.to_string(),
                    checkpoint.revision as i64,
                    checkpoint.schema_version as i64,
                    checkpoint.boundary,
                    payload,
                    checkpoint.created_at.to_rfc3339()
                ],
            )
            .map_err(backend)?;
        Ok(())
    }

    async fn get_checkpoint(
        &self,
        run_id: Uuid,
    ) -> Result<Option<crate::ExecutionCheckpoint>, StorageError> {
        let connection = self.connection.lock().await;
        let row: Option<(i64, i64, String, String, String)> = connection
            .query_row(
                "SELECT revision, schema_version, boundary, payload_json, created_at FROM execution_checkpoints WHERE run_id = ?1",
                [run_id.to_string()],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )
            .optional()
            .map_err(backend)?;

        row.map(
            |(revision, schema_version, boundary, payload, created_at)| {
                Ok(crate::ExecutionCheckpoint {
                    run_id,
                    revision: u64::try_from(revision)
                        .map_err(|error| StorageError::Backend(error.to_string()))?,
                    schema_version: u32::try_from(schema_version)
                        .map_err(|error| StorageError::Backend(error.to_string()))?,
                    boundary,
                    payload: serde_json::from_str(&payload)
                        .map_err(|error| StorageError::Backend(error.to_string()))?,
                    created_at: parse_time(&created_at)?,
                })
            },
        )
        .transpose()
    }
}

#[cfg(test)]
mod checkpoint_tests {
    use super::*;
    use crate::{CheckpointStore, ExecutionCheckpoint, StoredRun, StoredRunStatus};
    use chrono::Utc;
    use serde_json::json;

    fn run(id: Uuid) -> StoredRun {
        StoredRun {
            id,
            conversation_id: None,
            agent: "test".into(),
            input: "test".into(),
            status: StoredRunStatus::Queued,
            created_at: Utc::now(),
            started_at: None,
            finished_at: None,
            response: None,
            error: None,
        }
    }

    fn checkpoint(run_id: Uuid, revision: u64) -> ExecutionCheckpoint {
        ExecutionCheckpoint {
            run_id,
            revision,
            schema_version: 1,
            boundary: "after_tool_result".into(),
            payload: json!({"messages": [], "iteration": 2}),
            created_at: Utc::now(),
        }
    }

    #[tokio::test]
    async fn checkpoints_round_trip_and_reject_revision_regression_or_conflicts() {
        let path = std::env::temp_dir().join(format!("eme-checkpoints-{}.sqlite", Uuid::new_v4()));
        let store = SqliteExecutionStore::open(&path).unwrap();
        let run_id = Uuid::new_v4();
        store.insert_run(run(run_id)).await.unwrap();

        let first = checkpoint(run_id, 1);
        store.save_checkpoint(first.clone()).await.unwrap();
        // Repeating the exact revision/payload is idempotent.
        store.save_checkpoint(first.clone()).await.unwrap();

        let restored = store.get_checkpoint(run_id).await.unwrap().unwrap();
        assert_eq!(restored.payload, first.payload);
        assert_eq!(restored.revision, first.revision);

        let mut conflict = first;
        conflict.payload = json!({"different": true});
        assert!(store.save_checkpoint(conflict).await.is_err());

        store.save_checkpoint(checkpoint(run_id, 2)).await.unwrap();
        assert_eq!(
            store
                .get_checkpoint(run_id)
                .await
                .unwrap()
                .unwrap()
                .revision,
            2
        );
        assert!(store.save_checkpoint(checkpoint(run_id, 1)).await.is_err());

        drop(store);
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn checkpoint_requires_an_existing_run() {
        let path = std::env::temp_dir().join(format!("eme-checkpoints-{}.sqlite", Uuid::new_v4()));
        let store = SqliteExecutionStore::open(&path).unwrap();
        assert!(
            store
                .save_checkpoint(checkpoint(Uuid::new_v4(), 1))
                .await
                .is_err()
        );
        drop(store);
        let _ = std::fs::remove_file(path);
    }
}
