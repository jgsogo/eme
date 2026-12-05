//! Tool adapters for creating, listing and removing scheduled agent tasks.

mod types;
pub(crate) use types::{TaskAdd, TaskList, TaskRemove};

use crate::NewTask;
use agent_artifacts::{ArtifactRef, ArtifactValidation};
use agent_runtime::{Tool, ToolContext, ToolError};
use async_trait::async_trait;
use serde_json::{Value, json};
use uuid::Uuid;

fn user(context: &ToolContext) -> Result<&str, ToolError> {
    context
        .user_id
        .as_deref()
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| ToolError::Execution("this operation requires an authenticated user".into()))
}
fn output(value: Value) -> Result<String, ToolError> {
    serde_json::to_string_pretty(&value).map_err(|e| ToolError::Execution(e.to_string()))
}

/// Resolve a one-time execution instant through the scoped artifact store.
/// Cron expressions remain canonical scheduler configuration.
async fn resolve_at_artifact(
    context: &ToolContext,
    arguments: &mut Value,
) -> Result<(), ToolError> {
    let Some(value) = arguments
        .get("at")
        .filter(|value| !value.is_null())
        .cloned()
    else {
        return Ok(());
    };
    let reference: ArtifactRef = serde_json::from_value(value).map_err(|error| {
        ToolError::Execution(format!(
            "'at' must be a temporal.resolved_datetime artifact reference: {error}"
        ))
    })?;
    if reference.type_id != "temporal.resolved_datetime"
        || !matches!(reference.schema_version, 1 | 2)
    {
        return Err(ToolError::Execution(
            "'at' must reference a supported temporal.resolved_datetime artifact".into(),
        ));
    }
    let access = context.artifacts.as_ref().ok_or_else(|| {
        ToolError::Configuration(
            "one-time task scheduling requires authenticated scoped artifact access".into(),
        )
    })?;
    let artifact = access.get(&reference).await.map_err(|error| {
        ToolError::Execution(format!(
            "cannot access scheduled execution datetime: {error}"
        ))
    })?;
    if artifact.metadata.validation != ArtifactValidation::Validated {
        return Err(ToolError::Execution(
            "scheduled execution datetime artifact is not validated".into(),
        ));
    }
    let datetime = artifact
        .value
        .get("datetime")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            ToolError::Execution(
                "temporal.resolved_datetime artifact does not contain a datetime".into(),
            )
        })?;
    let parsed = chrono::DateTime::parse_from_rfc3339(datetime).map_err(|error| {
        ToolError::Execution(format!(
            "temporal.resolved_datetime artifact contains an invalid datetime: {error}"
        ))
    })?;
    if artifact
        .value
        .get("unix_timestamp")
        .and_then(Value::as_i64)
        .is_some_and(|timestamp| timestamp != parsed.timestamp())
        || (reference.schema_version == 2
            && artifact
                .value
                .get("unix_timestamp")
                .and_then(Value::as_i64)
                .is_none())
    {
        return Err(ToolError::Execution(
            "temporal.resolved_datetime artifact has inconsistent timestamp metadata".into(),
        ));
    }
    let object = arguments
        .as_object_mut()
        .ok_or_else(|| ToolError::Execution("task arguments must be a JSON object".into()))?;
    object.insert("at".into(), Value::String(parsed.to_rfc3339()));
    Ok(())
}

#[async_trait]
impl Tool for TaskList {
    async fn execute(&self, context: &ToolContext, _arguments: Value) -> Result<String, ToolError> {
        let tasks = self.0.list(user(context)?);
        output(json!({"tasks": tasks}))
    }
}

#[async_trait]
impl Tool for TaskAdd {
    async fn execute(&self, context: &ToolContext, arguments: Value) -> Result<String, ToolError> {
        let mut arguments = arguments;
        resolve_at_artifact(context, &mut arguments).await?;
        let mut new_task: NewTask = serde_json::from_value(arguments)
            .map_err(|e| ToolError::Execution(format!("invalid task definition: {e}")))?;
        // Family context is selected and authorized by the authenticated console API,
        // never by model-generated tool arguments.
        new_task.family_id = None;
        let task = self
            .0
            .add(user(context)?, new_task)
            .map_err(|e| ToolError::Execution(e.to_string()))?;
        output(json!({"task": task}))
    }
}

#[async_trait]
impl Tool for TaskRemove {
    async fn execute(&self, context: &ToolContext, arguments: Value) -> Result<String, ToolError> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| ToolError::Execution("'id' must be a UUID string".into()))?;
        let id = Uuid::parse_str(id)
            .map_err(|e| ToolError::Execution(format!("invalid task id: {e}")))?;
        self.0
            .remove(user(context)?, id)
            .map_err(|e| ToolError::Execution(e.to_string()))?;
        output(json!({"removed": id}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_artifacts::{ArtifactProvenance, ArtifactScope, InMemoryArtifactStore, NewArtifact};
    use agent_runtime::{ToolDefinition, ToolDispatcher, ToolRegistry};
    use chrono::{SecondsFormat, Utc};
    use std::{fs, sync::Arc};
    use uuid::Uuid;

    struct SeedDatetimeArtifact;

    #[async_trait]
    impl Tool for SeedDatetimeArtifact {
        async fn execute(
            &self,
            context: &ToolContext,
            _arguments: Value,
        ) -> Result<String, ToolError> {
            let now = Utc::now() + chrono::Duration::hours(1);
            let access = context
                .artifacts
                .as_ref()
                .ok_or_else(|| ToolError::Configuration("artifact access is required".into()))?;
            let descriptor = access
                .create(NewArtifact {
                    type_id: "temporal.resolved_datetime".into(),
                    schema_version: 2,
                    description: "Test execution instant".into(),
                    scope: ArtifactScope::Conversation {
                        conversation_id: context.conversation_id.clone().unwrap(),
                    },
                    provenance: ArtifactProvenance {
                        source: "tasks.test".into(),
                        run_id: context.run_id,
                        parents: Vec::new(),
                    },
                    validation: ArtifactValidation::Validated,
                    expires_at: None,
                    value: json!({
                        "datetime": now.to_rfc3339_opts(SecondsFormat::Millis, true),
                        "date": now.date_naive().to_string(),
                        "timezone": "UTC",
                        "utc_offset": "+00:00",
                        "abbreviation": "UTC",
                        "unix_timestamp": now.timestamp(),
                        "unix_timestamp_millis": now.timestamp_millis(),
                        "resolved_at": Utc::now().to_rfc3339(),
                        "interpretation": { "kind": "clock", "timezone": "UTC" }
                    }),
                })
                .await
                .map_err(|error| ToolError::Execution(error.to_string()))?;
            serde_json::to_string(&json!({"artifact": descriptor}))
                .map_err(|error| ToolError::Execution(error.to_string()))
        }
    }

    #[tokio::test]
    async fn one_time_tasks_resolve_datetime_artifacts_before_persisting() {
        let directory = std::env::temp_dir().join(format!("tasks-artifacts-{}", Uuid::new_v4()));
        fs::create_dir_all(&directory).unwrap();
        let tasks = crate::TaskRegistry::load(&directory).unwrap();
        tasks.validate_agents(["assistant".to_owned()]).unwrap();

        let store = Arc::new(InMemoryArtifactStore::new());
        let mut registry = ToolRegistry::new(store);
        registry
            .register(
                ToolDefinition {
                    name: "seed_datetime".into(),
                    description: "Seed test datetime".into(),
                    parameters: json!({"type": "object"}),
                },
                SeedDatetimeArtifact,
            )
            .unwrap();
        registry
            .register(
                ToolDefinition {
                    name: "tasks.add".into(),
                    description: "Add task".into(),
                    parameters: json!({"type": "object"}),
                },
                TaskAdd(tasks.clone()),
            )
            .unwrap();

        let context = ToolContext {
            user_id: Some("user-1".into()),
            conversation_id: Some("conversation-1".into()),
            run_id: Some(Uuid::new_v4()),
            ..ToolContext::default()
        };
        let seeded = registry
            .execute(&context, "seed_datetime", json!({}))
            .await
            .unwrap();
        let seeded: Value = serde_json::from_str(&seeded).unwrap();
        let result = registry
            .execute(
                &context,
                "tasks.add",
                json!({
                    "name": "one-time",
                    "agent": "assistant",
                    "prompt": "run the task",
                    "at": seeded["artifact"]["reference"]
                }),
            )
            .await
            .unwrap();
        let result: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(result["task"]["name"], "one-time");
        assert!(result["task"]["at"].is_string());

        // next_run is intentionally omitted from the model-facing Task JSON, but
        // it must be computed and persisted by the scheduler registry.
        let task = tasks
            .list("user-1")
            .into_iter()
            .find(|task| task.name == "one-time")
            .unwrap();
        assert!(task.next_run.is_some());
        let persisted = fs::read_to_string(directory.join(format!("{}.toml", task.id))).unwrap();
        assert!(persisted.contains("next_run"));

        fs::remove_dir_all(directory).unwrap();
    }

    #[tokio::test]
    async fn one_time_tasks_reject_raw_timestamps() {
        let mut arguments = json!({"at": "2026-12-04T10:00:00Z"});
        assert!(
            resolve_at_artifact(&ToolContext::default(), &mut arguments)
                .await
                .is_err()
        );
    }
}
