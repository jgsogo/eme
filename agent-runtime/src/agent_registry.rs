//! Loads agent definitions and validates their capability and executable-tool references.

use std::{collections::BTreeMap, path::Path};

use agent_config::{ConfigError, read_toml_dir};
use agent_models::Registry as ModelRegistry;

use crate::{AgentDefinition, ToolRegistry};

#[derive(Default, Clone)]
pub struct AgentRegistry {
    agents: BTreeMap<String, AgentDefinition>,
}

impl AgentRegistry {
    pub fn load(data_dir: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let data_dir = data_dir.as_ref();
        let loaded = read_toml_dir::<AgentDefinition>(data_dir)?;

        if loaded.is_empty() {
            return Err(ConfigError::no_files("agent", data_dir));
        }

        let mut registry = Self::default();

        for (path, definition) in loaded {
            if definition.name.trim().is_empty() {
                return Err(ConfigError::invalid(
                    "agent",
                    Some(path),
                    "agent name cannot be empty",
                ));
            }

            if definition.capabilities.is_empty() {
                return Err(ConfigError::invalid(
                    "agent",
                    Some(path),
                    format!(
                        "agent '{}' must declare at least one model capability",
                        definition.name
                    ),
                ));
            }

            let mut seen_capabilities = std::collections::HashSet::new();
            for capability in &definition.capabilities {
                if !seen_capabilities.insert(*capability) {
                    return Err(ConfigError::invalid(
                        "agent",
                        Some(path),
                        format!(
                            "agent '{}' declares capability '{capability:?}' more than once",
                            definition.name
                        ),
                    ));
                }
            }

            if registry.agents.contains_key(&definition.name) {
                return Err(ConfigError::duplicate("agent", definition.name, Some(path)));
            }

            registry.agents.insert(definition.name.clone(), definition);
        }

        Ok(registry)
    }

    /// Load and validate all agents against the configured models and registered tools.
    pub fn load_validated(
        data_dir: impl AsRef<Path>,
        models: &ModelRegistry,
        tools: &ToolRegistry,
    ) -> Result<Self, ConfigError> {
        let registry = Self::load(data_dir)?;
        registry.validate_references(models, tools)?;
        Ok(registry)
    }

    /// Check all cross-references and report every issue in one structured error.
    ///
    /// Model checks inspect provider configuration only; they do not require API
    /// credentials. Tool checks require an executable implementation to have
    /// been registered in the runtime tool registry.
    pub fn validate_references(
        &self,
        models: &ModelRegistry,
        tools: &ToolRegistry,
    ) -> Result<(), ConfigError> {
        let mut issues = Vec::new();

        for agent in self.agents.values() {
            if !models.contains_compatible_model(&agent.capabilities) {
                issues.push(format!(
                    "Agent '{}' requires capabilities {:?}, but no configured model satisfies all of them",
                    agent.name, agent.capabilities
                ));
            }

            let mut seen_delegates = std::collections::HashSet::new();
            for delegate in &agent.allowed_delegates {
                if !seen_delegates.insert(delegate) {
                    issues.push(format!(
                        "Agent '{}' lists delegate '{}' more than once",
                        agent.name, delegate
                    ));
                } else if !self.agents.contains_key(delegate) {
                    issues.push(format!(
                        "Agent '{}' is allowed to delegate to unknown agent '{}'",
                        agent.name, delegate
                    ));
                }
            }

            let mut seen_tools = std::collections::HashSet::new();
            for tool_name in &agent.tools {
                if !seen_tools.insert(tool_name) {
                    issues.push(format!(
                        "Agent '{}' lists tool '{}' more than once",
                        agent.name, tool_name
                    ));
                } else if !tools.contains(tool_name) {
                    issues.push(format!(
                        "Agent '{}' references tool '{}', but no executable implementation is registered",
                        agent.name, tool_name
                    ));
                }
            }
        }

        if issues.is_empty() {
            Ok(())
        } else {
            Err(ConfigError::invalid(
                "agent references",
                None::<&Path>,
                issues.join("; "),
            ))
        }
    }

    pub fn get(&self, name: &str) -> Option<&AgentDefinition> {
        self.agents.get(name)
    }

    pub fn definitions(&self) -> impl Iterator<Item = &AgentDefinition> {
        self.agents.values()
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::{Path, PathBuf},
    };

    use agent_models::Registry as ModelRegistry;
    use async_trait::async_trait;
    use serde_json::{Value, json};

    use crate::{Tool, ToolContext, ToolDefinition, ToolRegistry};

    use super::AgentRegistry;

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("agent-registry-test-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(path.join("agents")).unwrap();
            fs::create_dir_all(path.join("providers")).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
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
        ) -> Result<String, crate::ToolError> {
            Ok(String::new())
        }
    }

    fn fixture(
        capabilities: &[&str],
        tool_names: &[&str],
    ) -> (TestDirectory, ModelRegistry, AgentRegistry) {
        let directory = TestDirectory::new();
        fs::write(
            directory.path().join("providers/test.toml"),
            r#"
name = "test"
client = "gemini"
enabled = true
api_key_env = "TEST_API_KEY"

[[models]]
name = "test-model"
enabled = true
access_tier = "unknown"
capabilities = ["chat"]
"#,
        )
        .unwrap();

        let capabilities = capabilities
            .iter()
            .map(|capability| format!("    \"{capability}\",\n"))
            .collect::<String>();
        let tools = tool_names
            .iter()
            .map(|name| format!("    \"{name}\",\n"))
            .collect::<String>();
        fs::write(
            directory.path().join("agents/test.toml"),
            format!(
                r#"
name = "test-agent"
description = "Test agent"
capabilities = [
{capabilities}]
instructions = "Test instructions"
tools = [
{tools}]
"#
            ),
        )
        .unwrap();

        let models = ModelRegistry::load(directory.path()).unwrap();
        let agents = AgentRegistry::load(directory.path().join("agents")).unwrap();
        (directory, models, agents)
    }

    fn registered_tool() -> ToolRegistry {
        let mut tools = ToolRegistry::new(std::sync::Arc::new(
            agent_artifacts::InMemoryArtifactStore::new(),
        ));
        tools
            .register(
                ToolDefinition {
                    name: "test_tool".into(),
                    description: "A test tool".into(),
                    parameters: json!({"type": "object"}),
                },
                NoopTool,
            )
            .unwrap();
        tools
    }

    #[test]
    fn validates_existing_model_and_registered_tool() {
        let (directory, models, agents) = fixture(&["chat"], &["test_tool"]);
        let tools = registered_tool();

        assert!(agents.validate_references(&models, &tools).is_ok());
        assert!(
            AgentRegistry::load_validated(directory.path().join("agents"), &models, &tools).is_ok()
        );
    }

    #[test]
    fn reports_all_missing_references_together() {
        let (_directory, models, agents) = fixture(&["reasoning"], &["missing_tool"]);
        let tools = ToolRegistry::new(std::sync::Arc::new(
            agent_artifacts::InMemoryArtifactStore::new(),
        ));
        let error = agents.validate_references(&models, &tools).unwrap_err();

        let message = error.to_string();
        assert!(message.contains("requires capabilities [Reasoning]"));
        assert!(message.contains("no configured model satisfies all of them"));
        assert!(message.contains("tool 'missing_tool'"));
    }

    #[test]
    fn reports_duplicate_tool_references() {
        let (_directory, models, agents) = fixture(&["chat"], &["test_tool", "test_tool"]);
        let tools = registered_tool();
        let error = agents.validate_references(&models, &tools).unwrap_err();

        assert!(
            error
                .to_string()
                .contains("lists tool 'test_tool' more than once")
        );
    }

    #[test]
    fn reports_agent_configuration_contract_errors() {
        let directory = TestDirectory::new();
        let agents_dir = directory.path().join("agents");

        // Missing directories and malformed TOML retain distinct error types.
        assert!(matches!(
            AgentRegistry::load(directory.path().join("missing")),
            Err(agent_config::ConfigError::Io { .. })
        ));
        let malformed = agents_dir.join("malformed.toml");
        fs::write(&malformed, "name = [").unwrap();
        assert!(matches!(
            AgentRegistry::load(&agents_dir),
            Err(agent_config::ConfigError::Parse { .. })
        ));
        fs::remove_file(malformed).unwrap();

        // Invalid definitions and duplicate identifiers fail during loading.
        fs::write(
            agents_dir.join("invalid.toml"),
            r#"
name = ""
description = "Invalid agent"
capabilities = ["chat"]
instructions = "Test"
"#,
        )
        .unwrap();
        assert!(matches!(
            AgentRegistry::load(&agents_dir),
            Err(agent_config::ConfigError::Invalid { .. })
        ));
        fs::remove_file(agents_dir.join("invalid.toml")).unwrap();

        // Empty and duplicate capability declarations are invalid.
        let empty_capabilities = agents_dir.join("empty-capabilities.toml");
        fs::write(
            &empty_capabilities,
            r#"
name = "empty-capabilities"
description = "Invalid agent"
capabilities = []
instructions = "Test"
"#,
        )
        .unwrap();
        assert!(matches!(
            AgentRegistry::load(&agents_dir),
            Err(agent_config::ConfigError::Invalid { .. })
        ));
        fs::remove_file(empty_capabilities).unwrap();

        let duplicate_capabilities = agents_dir.join("duplicate-capabilities.toml");
        fs::write(
            &duplicate_capabilities,
            r#"
name = "duplicate-capabilities"
description = "Invalid agent"
capabilities = ["chat", "chat"]
instructions = "Test"
"#,
        )
        .unwrap();
        assert!(matches!(
            AgentRegistry::load(&agents_dir),
            Err(agent_config::ConfigError::Invalid { .. })
        ));
        fs::remove_file(duplicate_capabilities).unwrap();

        let definition = r#"
name = "duplicate"
description = "Test agent"
capabilities = ["chat"]
instructions = "Test"
"#;
        fs::write(agents_dir.join("a.toml"), definition).unwrap();
        fs::write(agents_dir.join("b.toml"), definition).unwrap();
        assert!(matches!(
            AgentRegistry::load(&agents_dir),
            Err(agent_config::ConfigError::Duplicate { .. })
        ));
    }
}
