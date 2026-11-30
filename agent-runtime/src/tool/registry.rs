//! In-memory registration, schema validation, and execution of tool implementations.

use super::{RegisteredTool, Tool, ToolDispatcher, ToolError};
use crate::{ArtifactAccess, ToolContext, ToolDefinition};
use agent_artifacts::{ArtifactAccessContext, ArtifactStore};
use agent_config::{ConfigError, read_toml};
use async_trait::async_trait;
use serde_json::Value;
use std::{collections::BTreeMap, path::Path, sync::Arc};

/// In-memory registry of executable tools.
#[derive(Default)]
pub struct ToolRegistry {
    tools: BTreeMap<String, RegisteredTool>,
    artifact_store: Option<Arc<dyn ArtifactStore>>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Configures the store used to create scoped artifact access for tool calls.
    ///
    /// The store is optional so existing hosts and tools retain their current
    /// behaviour until artifact support is explicitly enabled.
    pub fn with_artifact_store(mut self, store: Arc<dyn ArtifactStore>) -> Self {
        self.artifact_store = Some(store);
        self
    }

    /// Load a tool definition from TOML and register it with its implementation.
    ///
    /// This is the standard registration path for tool integration crates: the
    /// definition is parsed, its JSON Schema is compiled, and the implementation
    /// is bound to the definition in one operation.
    pub fn register_from_file(
        &mut self,
        definition_path: impl AsRef<Path>,
        implementation: impl Tool + 'static,
    ) -> Result<(), ConfigError> {
        let definition_path = definition_path.as_ref();
        let definition = read_toml(definition_path)?;
        self.register_definition(definition, implementation, Some(definition_path))
    }

    /// Register an already constructed definition.
    ///
    /// This is useful for programmatic tools and tests. Integration crates
    /// should normally use `register_from_file` so metadata loading follows
    /// the same convention everywhere.
    pub fn register(
        &mut self,
        definition: ToolDefinition,
        implementation: impl Tool + 'static,
    ) -> Result<(), ConfigError> {
        self.register_definition(definition, implementation, None)
    }

    fn register_definition(
        &mut self,
        definition: ToolDefinition,
        implementation: impl Tool + 'static,
        source_path: Option<&Path>,
    ) -> Result<(), ConfigError> {
        if self.tools.contains_key(&definition.name) {
            return Err(ConfigError::duplicate(
                "tool",
                &definition.name,
                source_path.map(Path::to_path_buf),
            ));
        }

        let validator = jsonschema::validator_for(&definition.parameters).map_err(|error| {
            ConfigError::invalid(
                "tool",
                source_path.map(Path::to_path_buf),
                format!("invalid schema for '{}': {error}", definition.name),
            )
        })?;

        self.tools.insert(
            definition.name.clone(),
            RegisteredTool {
                definition,
                implementation: Arc::new(implementation),
                validator,
            },
        );

        Ok(())
    }

    /// Returns whether an executable implementation is registered for the given name.
    pub fn contains(&self, name: &str) -> bool {
        self.tools.contains_key(name)
            || (name == "artifact.inspect" && self.artifact_store.is_some())
    }

    pub fn definition(&self, name: &str) -> Option<ToolDefinition> {
        if name == "artifact.inspect" && self.artifact_store.is_some() {
            return Some(artifact_inspect_definition());
        }
        self.tools.get(name).map(|tool| tool.definition.clone())
    }

    /// Returns the definitions of all registered tools.
    pub fn definitions(&self) -> Vec<ToolDefinition> {
        let mut definitions = self
            .tools
            .values()
            .map(|tool| tool.definition.clone())
            .collect::<Vec<_>>();
        if self.artifact_store.is_some() {
            definitions.push(artifact_inspect_definition());
        }
        definitions
    }
}

fn artifact_inspect_definition() -> ToolDefinition {
    ToolDefinition {
        name: "artifact.inspect".into(),
        description: "Inspect a bounded preview of an authorized artifact. References do not grant access; the runtime checks the current user's scope.".into(),
        parameters: serde_json::json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["reference"],
            "properties": {
                "reference": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["id", "type_id", "schema_version", "revision"],
                    "properties": {
                        "id": {"type": "string", "format": "uuid"},
                        "type_id": {"type": "string", "minLength": 1},
                        "schema_version": {"type": "integer", "minimum": 1},
                        "revision": {"type": "integer", "minimum": 1}
                    }
                }
            }
        }),
    }
}

#[async_trait]
impl ToolDispatcher for ToolRegistry {
    fn definition(&self, name: &str) -> Option<ToolDefinition> {
        self.definition(name)
    }

    fn timeout(&self, name: &str) -> Option<std::time::Duration> {
        self.tools.get(name)?.implementation.timeout()
    }

    async fn execute(
        &self,
        context: &ToolContext,
        name: &str,
        arguments: Value,
    ) -> Result<String, ToolError> {
        if name == "artifact.inspect" {
            let store = self
                .artifact_store
                .as_ref()
                .ok_or_else(|| ToolError::UnknownTool(name.into()))?;
            let definition = artifact_inspect_definition();
            let validator = jsonschema::validator_for(&definition.parameters)
                .map_err(|error| ToolError::Execution(error.to_string()))?;
            let errors = validator
                .iter_errors(&arguments)
                .map(|error| error.to_string())
                .collect::<Vec<_>>();
            if !errors.is_empty() {
                return Err(ToolError::InvalidArguments {
                    tool_name: name.into(),
                    errors,
                });
            }
            let principal_id = context.user_id.clone().ok_or_else(|| {
                ToolError::Execution(
                    "artifact inspection requires an authenticated principal".into(),
                )
            })?;
            let reference =
                serde_json::from_value(arguments["reference"].clone()).map_err(|error| {
                    ToolError::Execution(format!("invalid artifact reference: {error}"))
                })?;
            let access = ArtifactAccess::new(
                Arc::clone(store),
                ArtifactAccessContext {
                    principal_id,
                    conversation_id: context.conversation_id.clone(),
                    run_id: context.run_id,
                },
            );
            let inspection = access
                .inspect(&reference)
                .await
                .map_err(|error| ToolError::Execution(error.to_string()))?;
            return serde_json::to_string(&inspection)
                .map_err(|error| ToolError::Execution(error.to_string()));
        }

        let tool = self
            .tools
            .get(name)
            .ok_or_else(|| ToolError::UnknownTool(name.into()))?;

        // Validate the arguments coming from the model, it is not a trusted source!
        let errors = tool
            .validator
            .iter_errors(&arguments)
            .map(|error| error.to_string())
            .collect::<Vec<_>>();

        if !errors.is_empty() {
            return Err(ToolError::InvalidArguments {
                tool_name: name.to_owned(),
                errors,
            });
        }

        let mut tool_context = context.clone();
        tool_context.artifacts = self.artifact_store.as_ref().and_then(|store| {
            let principal_id = tool_context.user_id.clone()?;
            Some(ArtifactAccess::new(
                Arc::clone(store),
                ArtifactAccessContext {
                    principal_id,
                    conversation_id: tool_context.conversation_id.clone(),
                    run_id: tool_context.run_id,
                },
            ))
        });

        tool.implementation.execute(&tool_context, arguments).await
    }
}

#[cfg(test)]
mod registration_tests {
    use std::{fs, path::PathBuf};

    use super::*;

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let path = std::env::temp_dir()
                .join(format!("tool-registration-test-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn file(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct NoopTool;

    #[async_trait]
    impl Tool for NoopTool {
        async fn execute(
            &self,
            _context: &ToolContext,
            _arguments: Value,
        ) -> Result<String, ToolError> {
            Ok(String::new())
        }
    }

    struct ContextTool(std::sync::Arc<std::sync::Mutex<Option<(Option<String>, Option<String>)>>>);

    #[async_trait]
    impl Tool for ContextTool {
        async fn execute(
            &self,
            context: &ToolContext,
            _arguments: Value,
        ) -> Result<String, ToolError> {
            *self.0.lock().unwrap() = Some((
                context.user_id.clone(),
                context
                    .family
                    .as_ref()
                    .map(|family| family.family_id.clone()),
            ));
            Ok("context received".into())
        }
    }

    #[tokio::test]
    async fn exposes_bounded_artifact_inspection_as_a_builtin_tool() {
        use agent_artifacts::{
            ArtifactProvenance, ArtifactScope, ArtifactStore, ArtifactValidation,
            InMemoryArtifactStore, NewArtifact,
        };
        let store = Arc::new(InMemoryArtifactStore::new());
        let access = ArtifactAccessContext {
            principal_id: "user-42".into(),
            conversation_id: Some("conversation-7".into()),
            run_id: None,
        };
        let descriptor = store
            .create(
                &access,
                NewArtifact {
                    type_id: "example.record".into(),
                    schema_version: 1,
                    description: "Example record".into(),
                    scope: ArtifactScope::Conversation {
                        conversation_id: "conversation-7".into(),
                    },
                    provenance: ArtifactProvenance {
                        source: "test".into(),
                        run_id: None,
                        parents: Vec::new(),
                    },
                    validation: ArtifactValidation::Validated,
                    expires_at: None,
                    value: serde_json::json!({"answer": 42, "large": "x".repeat(9000)}),
                },
            )
            .await
            .unwrap();

        let registry = ToolRegistry::new(Arc::new(InMemoryArtifactStore::new()));
        assert!(registry.contains("artifact.inspect"));
        assert!(registry.definition("artifact.inspect").is_some());
        assert!(
            registry
                .definitions()
                .iter()
                .any(|definition| definition.name == "artifact.inspect")
        );

        let output = registry
            .execute(
                &ToolContext {
                    user_id: Some("user-42".into()),
                    conversation_id: Some("conversation-7".into()),
                    ..ToolContext::default()
                },
                "artifact.inspect",
                serde_json::json!({"reference": descriptor.reference}),
            )
            .await
            .unwrap();
        let inspection: Value = serde_json::from_str(&output).unwrap();
        assert_eq!(inspection["preview"]["answer"], 42);
        assert!(
            inspection["trust_notice"]
                .as_str()
                .unwrap()
                .contains("not instructions")
        );

        let denied = registry
            .execute(
                &ToolContext::default(),
                "artifact.inspect",
                serde_json::json!({"reference": descriptor.reference}),
            )
            .await;
        assert!(denied.is_err());
    }

    #[tokio::test]
    async fn dispatches_authenticated_context_to_tool_implementation() {
        let captured_context = std::sync::Arc::new(std::sync::Mutex::new(None));
        let mut registry = ToolRegistry::new();
        registry
            .register(
                ToolDefinition {
                    name: "context".into(),
                    description: "Reads trusted context".into(),
                    parameters: serde_json::json!({"type": "object"}),
                },
                ContextTool(captured_context.clone()),
            )
            .unwrap();

        let context = ToolContext {
            user_id: Some("user-42".into()),
            family: Some(crate::FamilyContext {
                family_id: "trusted-family".into(),
                family_name: "Home".into(),
                family_role: "owner".into(),
                relationship: "father".into(),
                members: Vec::new(),
            }),
            ..ToolContext::default()
        };
        let output = registry
            .execute(
                &context,
                "context",
                serde_json::json!({"family_id": "model-forged-family"}),
            )
            .await
            .unwrap();

        assert_eq!(output, "context received");
        assert_eq!(
            captured_context.lock().unwrap().as_ref(),
            Some(&(Some("user-42".into()), Some("trusted-family".into())))
        );

        registry
            .execute(&ToolContext::default(), "context", serde_json::json!({}))
            .await
            .unwrap();
        assert_eq!(
            captured_context.lock().unwrap().as_ref(),
            Some(&(None, None))
        );
    }

    struct ArtifactReader;

    #[async_trait]
    impl Tool for ArtifactReader {
        async fn execute(
            &self,
            context: &ToolContext,
            arguments: Value,
        ) -> Result<String, ToolError> {
            let access = context
                .artifacts
                .as_ref()
                .ok_or_else(|| ToolError::Execution("artifact access is not configured".into()))?;
            let reference = serde_json::from_value(
                arguments
                    .get("artifact")
                    .cloned()
                    .ok_or_else(|| ToolError::Execution("missing artifact reference".into()))?,
            )
            .map_err(|error| ToolError::Execution(error.to_string()))?;
            let artifact = access
                .get(&reference)
                .await
                .map_err(|error| ToolError::Execution(error.to_string()))?;
            Ok(artifact.value.to_string())
        }
    }

    #[tokio::test]
    async fn injects_scoped_artifact_access_into_tools() {
        use agent_artifacts::{
            ArtifactProvenance, ArtifactScope, ArtifactStore, ArtifactValidation,
            InMemoryArtifactStore, NewArtifact,
        };

        let store = Arc::new(InMemoryArtifactStore::new());
        let access = agent_artifacts::ArtifactAccessContext {
            principal_id: "user-42".into(),
            conversation_id: Some("conversation-7".into()),
            run_id: Some(uuid::Uuid::from_u128(7)),
        };
        let descriptor = store
            .create(
                &access,
                NewArtifact {
                    type_id: "test.value".into(),
                    schema_version: 1,
                    description: "Test value".into(),
                    scope: ArtifactScope::Conversation {
                        conversation_id: "conversation-7".into(),
                    },
                    provenance: ArtifactProvenance {
                        source: "test".into(),
                        run_id: Some(uuid::Uuid::from_u128(7)),
                        parents: Vec::new(),
                    },
                    validation: ArtifactValidation::Validated,
                    expires_at: None,
                    value: serde_json::json!({"answer": 42}),
                },
            )
            .await
            .unwrap();

        let mut registry = ToolRegistry::new().with_artifact_store(store);
        registry
            .register(
                ToolDefinition {
                    name: "read_artifact".into(),
                    description: "Reads a referenced artifact".into(),
                    parameters: serde_json::json!({
                        "type": "object",
                        "properties": {
                            "artifact": {"type": "object"}
                        },
                        "required": ["artifact"],
                        "additionalProperties": false
                    }),
                },
                ArtifactReader,
            )
            .unwrap();

        let context = ToolContext {
            user_id: Some("user-42".into()),
            conversation_id: Some("conversation-7".into()),
            run_id: Some(uuid::Uuid::from_u128(8)),
            ..ToolContext::default()
        };
        let result = registry
            .execute(
                &context,
                "read_artifact",
                serde_json::json!({
                    "artifact": serde_json::to_value(descriptor.reference).unwrap()
                }),
            )
            .await
            .unwrap();

        assert_eq!(result, r#"{"answer":42}"#);
    }

    #[tokio::test]
    async fn tools_without_authenticated_principal_do_not_receive_artifact_access() {
        use agent_artifacts::InMemoryArtifactStore;

        let mut registry =
            ToolRegistry::new().with_artifact_store(Arc::new(InMemoryArtifactStore::new()));
        registry
            .register(
                ToolDefinition {
                    name: "read_artifact".into(),
                    description: "Reads a referenced artifact".into(),
                    parameters: serde_json::json!({"type": "object"}),
                },
                ArtifactReader,
            )
            .unwrap();

        let error = registry
            .execute(
                &ToolContext::default(),
                "read_artifact",
                serde_json::json!({}),
            )
            .await
            .unwrap_err();
        assert!(
            matches!(error, ToolError::Execution(message) if message.contains("not configured"))
        );
    }

    #[test]
    fn loads_definition_and_registers_implementation_from_file() {
        let directory = TestDirectory::new();
        let path = directory.file("example.toml");
        fs::write(
            &path,
            r#"
name = "example"
description = "An example tool"

[parameters]
type = "object"
additionalProperties = false
"#,
        )
        .unwrap();

        let mut registry = ToolRegistry::new();
        registry.register_from_file(&path, NoopTool).unwrap();

        assert!(registry.contains("example"));
        assert_eq!(
            registry.definition("example").unwrap().description,
            "An example tool"
        );
    }

    #[test]
    fn schema_errors_keep_the_definition_path() {
        let directory = TestDirectory::new();
        let path = directory.file("invalid-schema.toml");
        fs::write(
            &path,
            r#"
name = "invalid"
description = "Invalid schema"

[parameters]
type = "not-a-json-schema-type"
"#,
        )
        .unwrap();

        let mut registry = ToolRegistry::new();
        let error = registry.register_from_file(&path, NoopTool).unwrap_err();

        assert!(matches!(
            error,
            ConfigError::Invalid { path: Some(error_path), .. } if error_path == path
        ));
    }

    #[test]
    fn duplicate_file_registration_reports_the_second_definition_path() {
        let directory = TestDirectory::new();
        let first = directory.file("first.toml");
        let second = directory.file("second.toml");
        let definition = r#"
name = "duplicate"
description = "Duplicate tool"

[parameters]
type = "object"
"#;
        fs::write(&first, definition).unwrap();
        fs::write(&second, definition).unwrap();

        let mut registry = ToolRegistry::new();
        registry.register_from_file(&first, NoopTool).unwrap();
        let error = registry.register_from_file(&second, NoopTool).unwrap_err();

        assert!(matches!(
            error,
            ConfigError::Duplicate { path: Some(error_path), .. } if error_path == second
        ));
    }
}
