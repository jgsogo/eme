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
    let Some(value) = arguments.get("at").filter(|value| !value.is_null()).cloned() else {
        return Ok(());
    };
    let reference: ArtifactRef = serde_json::from_value(value).map_err(|error| {
        ToolError::Execution(format!(
            "'at' must be a temporal.resolved_datetime artifact reference: {error}"
        ))
    })?;
    if reference.type_id != "temporal.resolved_datetime" || reference.schema_version != 1 {
        return Err(ToolError::Execution(
            "'at' must reference temporal.resolved_datetime schema version 1".into(),
        ));
    }
    let access = context.artifacts.as_ref().ok_or_else(|| {
        ToolError::Configuration(
            "one-time task scheduling requires authenticated scoped artifact access".into(),
        )
    })?;
    let artifact = access.get(&reference).await.map_err(|error| {
        ToolError::Execution(format!("cannot access scheduled execution datetime: {error}"))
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
    if artifact.value.get("unix_timestamp").and_then(Value::as_i64)
        != Some(parsed.timestamp())
    {
        return Err(ToolError::Execution(
            "temporal.resolved_datetime artifact has inconsistent timestamp metadata".into(),
        ));
    }
    let object = arguments.as_object_mut().ok_or_else(|| {
        ToolError::Execution("task arguments must be a JSON object".into())
    })?;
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
