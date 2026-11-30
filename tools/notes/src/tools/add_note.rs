//! Tool that creates a note for the authenticated user, optionally shared with a family.

use agent_artifacts::{ArtifactProvenance, ArtifactScope, ArtifactValidation, NewArtifact};
use agent_runtime::{Tool, ToolContext, ToolDefinition, ToolError};
use async_trait::async_trait;
use serde_json::{Value, json};

use crate::{NewNote, Note, NotesStore};

pub struct AddNote(NotesStore);

impl AddNote {
    pub(super) fn new(store: NotesStore) -> Self {
        Self(store)
    }
}

pub(super) fn definition() -> ToolDefinition {
    ToolDefinition {
        name: "notes.add".into(),
        description: "Create a note for the current user. Notes are private by default. To share a note with a family, provide that family's ID as family_id; the user must be a member of that family. Returns the persisted Note and a conversation artifact reference when the execution has an authenticated principal and trusted scope.".into(),
        parameters: json!({
            "type": "object",
            "properties": {
                "title": {
                    "type": "string",
                    "description": "Short descriptive title for the note"
                },
                "content": {
                    "type": "string",
                    "description": "The note content to save"
                },
                "family_id": {
                    "type": "string",
                    "description": "Optional ID of a family to share this note with. Omit to keep the note private."
                }
            },
            "required": ["title", "content"],
            "additionalProperties": false
        }),
    }
}

#[async_trait]
impl Tool for AddNote {
    async fn execute(&self, context: &ToolContext, args: Value) -> Result<String, ToolError> {
        let user = context
            .user_id
            .as_deref()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| {
                ToolError::Execution("notes require an authenticated user context".into())
            })?;
        let title = args
            .get("title")
            .and_then(Value::as_str)
            .filter(|title| !title.trim().is_empty())
            .ok_or_else(|| ToolError::Execution("'title' must be a non-empty string".into()))?;
        let content = args
            .get("content")
            .and_then(Value::as_str)
            .ok_or_else(|| ToolError::Execution("'content' must be a string".into()))?;
        let family_id = match args.get("family_id") {
            None | Some(Value::Null) => None,
            Some(Value::String(id)) if !id.trim().is_empty() => Some(id.trim().to_owned()),
            Some(_) => {
                return Err(ToolError::Execution(
                    "'family_id' must be a non-empty string when provided".into(),
                ));
            }
        };

        let note = self
            .0
            .create(NewNote {
                owner_id: user.to_owned(),
                family_id,
                title: title.to_owned(),
                content: content.to_owned(),
            })
            .await
            .map_err(|error| ToolError::Execution(error.to_string()))?;
        // The Note remains the canonical persisted resource. The artifact is
        // only a conversation-facing reference and bounded display projection.
        let artifact = store_note_artifact(context, &note).await;
        let mut response = json!({ "note": note });
        if let Some(artifact) = artifact {
            response["artifact"] = artifact;
        }
        serde_json::to_string(&response).map_err(|error| ToolError::Execution(error.to_string()))
    }
}


/// Persist a conversation-scoped reference to the Note without copying its body.
/// Artifact storage is best-effort: a failure must not make a successful note
/// creation retryable, which could otherwise create duplicate notes.
async fn store_note_artifact(context: &ToolContext, note: &Note) -> Option<Value> {
    let access = context.artifacts.as_ref()?;
    let scope = context
        .conversation_id
        .as_ref()
        .map(|conversation_id| ArtifactScope::Conversation {
            conversation_id: conversation_id.clone(),
        })
        .or_else(|| context.run_id.map(|run_id| ArtifactScope::Run { run_id }))?;

    match access
        .create(NewArtifact {
            type_id: "notes.note".into(),
            schema_version: 1,
            description: format!("Saved note: {}", note.title),
            scope,
            provenance: ArtifactProvenance {
                source: "notes.add".into(),
                run_id: context.run_id,
                parents: Vec::new(),
            },
            validation: ArtifactValidation::Validated,
            expires_at: None,
            value: json!({
                "note_id": note.id,
                "title": note.title,
                "_presentation": {
                    "title": "Note",
                    "fields": [
                        { "label": "Title", "path": "title" }
                    ]
                }
            }),
        })
        .await
    {
        Ok(descriptor) => serde_json::to_value(descriptor).ok(),
        Err(error) => {
            tracing::warn!(%error, note_id = %note.id, "note was saved but its conversation artifact could not be created");
            None
        }
    }
}
