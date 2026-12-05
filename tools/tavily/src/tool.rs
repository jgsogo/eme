//! Runtime adapter that validates arguments and executes Tavily searches.

#[path = "options/mod.rs"]
mod options;
use options::*;

use agent_runtime::{Tool, ToolContext, ToolError};
use async_trait::async_trait;
use serde_json::Value;

use crate::artifacts::create_search_artifact;
use crate::client::{SearchRequest, TavilyClient};

/// Searches the web using Tavily.
pub struct WebSearch;

fn default_max_results() -> u8 {
    5
}

fn default_search_depth() -> SearchDepth {
    SearchDepth::Basic
}

impl SearchDepth {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Basic => "basic",
            Self::Advanced => "advanced",
            Self::Fast => "fast",
            Self::UltraFast => "ultra-fast",
        }
    }
}

impl SearchTopic {
    fn as_str(&self) -> &'static str {
        match self {
            Self::General => "general",
            Self::News => "news",
            Self::Finance => "finance",
        }
    }
}

impl TimeRange {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::Year => "year",
        }
    }
}

#[async_trait]
impl Tool for WebSearch {
    async fn execute(&self, context: &ToolContext, arguments: Value) -> Result<String, ToolError> {
        let arguments: Arguments =
            serde_json::from_value(arguments).map_err(|error| ToolError::InvalidArguments {
                tool_name: "web_search".into(),
                errors: vec![error.to_string()],
            })?;

        let query = arguments.query.trim();
        if query.is_empty() {
            return Err(ToolError::InvalidArguments {
                tool_name: "web_search".into(),
                errors: vec!["'query' must not be empty".into()],
            });
        }

        let api_key = std::env::var("TAVILY_API_KEY")
            .map_err(|_| ToolError::Configuration("TAVILY_API_KEY env var not set".into()))?;

        let request = SearchRequest {
            query: query.to_owned(),
            search_depth: arguments.search_depth.as_str().to_owned(),
            topic: arguments.topic.as_str().to_owned(),
            max_results: arguments.max_results,
            time_range: arguments.time_range.map(|value| value.as_str().to_owned()),
            include_domains: arguments.include_domains,
            exclude_domains: arguments.exclude_domains,
        };

        let client =
            TavilyClient::new(api_key).map_err(|error| ToolError::Execution(error.to_string()))?;
        let response = client
            .search(&request)
            .await
            .map_err(|error| ToolError::Execution(error.to_string()))?;

        if let Some(artifact) = create_search_artifact(context, &response).await? {
            serde_json::to_string_pretty(&artifact)
                .map_err(|error| ToolError::Execution(error.to_string()))
        } else {
            // Preserve the inline response for unauthenticated/local executions,
            // where the runtime intentionally does not grant artifact access.
            serde_json::to_string_pretty(&response)
                .map_err(|error| ToolError::Execution(error.to_string()))
        }
    }
}
