//! Gmail API client and agent-facing tools.
use crate::GoogleCalendarRuntimeConfig;
use agent_artifacts::{ArtifactRef, ArtifactValidation};
use agent_runtime::{Tool, ToolContext, ToolError};
use agent_storage::{
    ExternalConnection, ExternalConnectionId, ExternalConnectionStatus, ExternalConnectionStore,
    UserId,
};
use async_trait::async_trait;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::{Client, Method};
use serde_json::{Value, json};
use std::str::FromStr;

const GMAIL_API: &str = "https://gmail.googleapis.com/gmail/v1/users/me";

struct AuthorizedGmail {
    connection_id: ExternalConnectionId,
    refresh_token: String,
    connection: ExternalConnection,
}

async fn authorize(
    runtime: &GoogleCalendarRuntimeConfig,
    context: &ToolContext,
    arguments: &Value,
    write: bool,
) -> Result<AuthorizedGmail, ToolError> {
    let user = context.user_id.as_deref().ok_or_else(|| {
        ToolError::Configuration("Gmail requires an authenticated EME user.".into())
    })?;
    let owner = UserId::from_str(user)
        .map_err(|_| ToolError::Configuration("Invalid authenticated EME user.".into()))?;
    let requested_id = arguments.get("connection_id").and_then(Value::as_str);
    let connections = runtime
        .connections
        .list_connections(owner)
        .await
        .map_err(|e| ToolError::Execution(e.to_string()))?;
    let required = if write {
        "https://www.googleapis.com/auth/gmail.modify"
    } else {
        "https://www.googleapis.com/auth/gmail.readonly"
    };
    let eligible: Vec<_> = connections
        .into_iter()
        .filter(|c| {
            let app_access = has_eme_gmail_access(&c.granted_scopes, write);
            c.provider == "google"
                && c.status == ExternalConnectionStatus::Active
                && app_access
                && (c.granted_scopes.iter().any(|s| s == required)
                    || (!write
                        && c.granted_scopes
                            .iter()
                            .any(|s| s == "https://www.googleapis.com/auth/gmail.modify")))
                && requested_id
                    .map(|id| id == c.id.to_string())
                    .unwrap_or(true)
        })
        .collect();
    let connection = match eligible.as_slice() {
        [one] => (*one).clone(),
        [] => {
            return Err(ToolError::Execution(if requested_id.is_some() {
                "The selected Google account is not connected or has not granted the required Gmail permission.".into()
            } else {
                "No connected Google account has granted the required Gmail permission. Reconnect Google and grant Gmail access.".into()
            }));
        }
        _ => {
            return Err(ToolError::Execution(format!(
                "More than one Google account has Gmail access. Supply connection_id to select one: {}",
                eligible
                    .iter()
                    .map(|c| c.id.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
    };
    let refresh_token = runtime
        .connections
        .refresh_token(owner, connection.id)
        .await
        .map_err(|e| ToolError::Execution(e.to_string()))?;
    Ok(AuthorizedGmail {
        connection_id: connection.id,
        refresh_token,
        connection,
    })
}

async fn access_token(
    runtime: &GoogleCalendarRuntimeConfig,
    authorized: &AuthorizedGmail,
) -> Result<String, ToolError> {
    runtime
        .refresh_access_token(authorized.connection_id, &authorized.refresh_token)
        .await
        .map_err(|e| ToolError::Execution(e.to_string()))
}

async fn gmail_request(
    token: &str,
    method: Method,
    path: &str,
    query: &[(&str, String)],
    body: Option<Value>,
) -> Result<Value, ToolError> {
    let client = Client::new();
    let mut request = client
        .request(method, format!("{GMAIL_API}/{path}"))
        .bearer_auth(token)
        .query(query);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request
        .send()
        .await
        .map_err(|e| ToolError::Execution(format!("Gmail request failed: {e}")))?;
    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|e| ToolError::Execution(format!("Could not read Gmail response: {e}")))?;
    if !status.is_success() {
        let detail = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| {
                v.pointer("/error/message")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| text.chars().take(1000).collect());
        return Err(ToolError::Execution(format!(
            "Gmail returned HTTP {status}: {detail}"
        )));
    }
    serde_json::from_str(&text)
        .map_err(|e| ToolError::Execution(format!("Invalid Gmail response: {e}")))
}

/// Read-only Gmail client used by the server-side incremental synchronizer.
pub struct GmailPollingClient {
    token: String,
    connection_id: ExternalConnectionId,
}

impl GmailPollingClient {
    pub async fn new(
        runtime: GoogleCalendarRuntimeConfig,
        user_id: &str,
        connection_id: &str,
    ) -> Result<Self, String> {
        let context = ToolContext::new(user_id);
        let arguments = json!({"connection_id": connection_id});
        let authorized = authorize(&runtime, &context, &arguments, false)
            .await
            .map_err(|error| error.to_string())?;
        let token = access_token(&runtime, &authorized)
            .await
            .map_err(|error| error.to_string())?;
        Ok(Self {
            token,
            connection_id: authorized.connection_id,
        })
    }

    pub fn connection_id(&self) -> String {
        self.connection_id.to_string()
    }

    pub async fn profile_history_id(&self) -> Result<String, String> {
        let profile = gmail_request(&self.token, Method::GET, "profile", &[], None)
            .await
            .map_err(|error| error.to_string())?;
        profile
            .get("historyId")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| "Gmail profile response did not contain historyId".to_owned())
    }

    pub async fn history_since(
        &self,
        start_history_id: &str,
    ) -> Result<(String, Vec<String>), String> {
        let mut page_token: Option<String> = None;
        let mut next_history_id = start_history_id.to_owned();
        let mut message_ids = std::collections::BTreeSet::new();
        loop {
            let mut query = vec![
                ("startHistoryId", start_history_id.to_owned()),
                ("historyTypes", "messageAdded".to_owned()),
                ("maxResults", "500".to_owned()),
            ];
            if let Some(token) = &page_token {
                query.push(("pageToken", token.clone()));
            }
            let page = gmail_request(&self.token, Method::GET, "history", &query, None)
                .await
                .map_err(|error| error.to_string())?;
            if let Some(id) = page.get("historyId").and_then(Value::as_str) {
                next_history_id = id.to_owned();
            }
            if let Some(history) = page.get("history").and_then(Value::as_array) {
                for entry in history {
                    if let Some(added) = entry.get("messagesAdded").and_then(Value::as_array) {
                        for item in added {
                            if let Some(id) = item.pointer("/message/id").and_then(Value::as_str) {
                                message_ids.insert(id.to_owned());
                            }
                        }
                    }
                }
            }
            page_token = page
                .get("nextPageToken")
                .and_then(Value::as_str)
                .map(str::to_owned);
            if page_token.is_none() {
                break;
            }
        }
        Ok((next_history_id, message_ids.into_iter().collect()))
    }

    pub async fn recent_message_ids(&self, query: &str) -> Result<Vec<String>, String> {
        let mut page_token: Option<String> = None;
        let mut message_ids = std::collections::BTreeSet::new();
        loop {
            let mut search = vec![("q", query.to_owned()), ("maxResults", "500".to_owned())];
            if let Some(token) = &page_token {
                search.push(("pageToken", token.clone()));
            }
            let page = gmail_request(&self.token, Method::GET, "messages", &search, None)
                .await
                .map_err(|error| error.to_string())?;
            if let Some(messages) = page.get("messages").and_then(Value::as_array) {
                for message in messages {
                    if let Some(id) = message.get("id").and_then(Value::as_str) {
                        message_ids.insert(id.to_owned());
                    }
                }
            }
            page_token = page
                .get("nextPageToken")
                .and_then(Value::as_str)
                .map(str::to_owned);
            if page_token.is_none() {
                break;
            }
        }
        Ok(message_ids.into_iter().collect())
    }

    pub async fn message_metadata(&self, message_id: &str) -> Result<Value, String> {
        if message_id.is_empty()
            || !message_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err("Invalid Gmail message ID".into());
        }
        gmail_request(
            &self.token,
            Method::GET,
            &format!("messages/{message_id}"),
            &[
                ("format", "metadata".into()),
                ("metadataHeaders", "From".into()),
                ("metadataHeaders", "To".into()),
                ("metadataHeaders", "Cc".into()),
                ("metadataHeaders", "Subject".into()),
                ("metadataHeaders", "Date".into()),
                ("metadataHeaders", "Message-ID".into()),
            ],
            None,
        )
        .await
        .map_err(|error| error.to_string())
    }

    /// Gmail itself evaluates the user's search syntax against this exact message.
    pub async fn matches_query(&self, message: &Value, query: &str) -> Result<bool, String> {
        if query.trim().is_empty() {
            return Ok(true);
        }
        let Some(message_id) = message
            .pointer("/payload/headers")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|header| {
                header
                    .get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|name| name.eq_ignore_ascii_case("Message-ID"))
            })
            .and_then(|header| header.get("value").and_then(Value::as_str))
            .map(|value| value.trim().trim_start_matches('<').trim_end_matches('>'))
            .filter(|value| !value.is_empty())
        else {
            // A malformed message without an RFC Message-ID cannot be matched
            // against Gmail's rfc822msgid search operator; don't block the cursor.
            return Ok(false);
        };
        let search = format!("rfc822msgid:{message_id} ({query})");
        let result = gmail_request(
            &self.token,
            Method::GET,
            "messages",
            &[("q", search), ("maxResults", "2".into())],
            None,
        )
        .await
        .map_err(|error| error.to_string())?;
        Ok(result
            .get("messages")
            .and_then(Value::as_array)
            .is_some_and(|items| {
                items.iter().any(|item| {
                    item.get("id").and_then(Value::as_str)
                        == message.get("id").and_then(Value::as_str)
                })
            }))
    }
}

pub(crate) struct GmailSearch {
    runtime: Option<GoogleCalendarRuntimeConfig>,
}
impl GmailSearch {
    pub(crate) fn new(runtime: Option<GoogleCalendarRuntimeConfig>) -> Self {
        Self { runtime }
    }
}
#[async_trait]
impl Tool for GmailSearch {
    async fn execute(&self, context: &ToolContext, args: Value) -> Result<String, ToolError> {
        let runtime = self
            .runtime
            .as_ref()
            .ok_or_else(|| ToolError::Configuration("Google OAuth is not configured.".into()))?;
        let query = args
            .get("query")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| ToolError::InvalidArguments {
                tool_name: "google.email.search".into(),
                errors: vec!["query must be a non-empty Gmail search query".into()],
            })?;
        let max = args
            .get("max_results")
            .and_then(Value::as_u64)
            .unwrap_or(20)
            .clamp(1, 100);
        let authorized = authorize(runtime, context, &args, false).await?;
        let token = access_token(runtime, &authorized).await?;
        let result = gmail_request(
            &token,
            Method::GET,
            "messages",
            &[("q", query.to_owned()), ("maxResults", max.to_string())],
            None,
        )
        .await?;
        let messages = result
            .get("messages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut summaries = Vec::new();
        for message in messages {
            let Some(id) = message.get("id").and_then(Value::as_str) else {
                continue;
            };
            let detail = gmail_request(
                &token,
                Method::GET,
                &format!("messages/{id}"),
                &[
                    ("format", "metadata".into()),
                    ("metadataHeaders", "From".into()),
                    ("metadataHeaders", "To".into()),
                    ("metadataHeaders", "Subject".into()),
                    ("metadataHeaders", "Date".into()),
                ],
                None,
            )
            .await?;
            summaries.push(json!({
                "id": id,
                "thread_id": detail.get("threadId"),
                "snippet": detail.get("snippet"),
                "internal_date": detail.get("internalDate"),
                "headers": selected_headers(&detail)
            }));
        }
        tracing::info!(audit_event="gmail_messages_read", operation="search", user_id=context.user_id.as_deref().unwrap_or("unknown"), connection_id=%authorized.connection.id, result_count=summaries.len(), "Gmail messages searched");
        Ok(json!({"messages": summaries, "result_count": summaries.len()}).to_string())
    }
}

pub(crate) struct GmailGetMessage {
    runtime: Option<GoogleCalendarRuntimeConfig>,
}
impl GmailGetMessage {
    pub(crate) fn new(runtime: Option<GoogleCalendarRuntimeConfig>) -> Self {
        Self { runtime }
    }
}
#[async_trait]
impl Tool for GmailGetMessage {
    async fn execute(&self, context: &ToolContext, args: Value) -> Result<String, ToolError> {
        let runtime = self
            .runtime
            .as_ref()
            .ok_or_else(|| ToolError::Configuration("Google OAuth is not configured.".into()))?;
        let mut arguments = args.clone();
        let id = if let Some(reference_value) = args.get("email") {
            let reference: ArtifactRef =
                serde_json::from_value(reference_value.clone()).map_err(|error| {
                    ToolError::InvalidArguments {
                        tool_name: "google.email.get".into(),
                        errors: vec![format!("email must be a valid artifact reference: {error}")],
                    }
                })?;
            if reference.type_id != "google.email_message_ref" || reference.schema_version != 1 {
                return Err(ToolError::InvalidArguments {
                    tool_name: "google.email.get".into(),
                    errors: vec!["email must reference google.email_message_ref version 1".into()],
                });
            }
            let access = context.artifacts.as_ref().ok_or_else(|| {
                ToolError::Configuration(
                    "Gmail email references require scoped artifact access.".into(),
                )
            })?;
            let artifact = access
                .get(&reference)
                .await
                .map_err(|error| ToolError::Execution(error.to_string()))?;
            if artifact.metadata.validation != ArtifactValidation::Validated {
                return Err(ToolError::InvalidArguments {
                    tool_name: "google.email.get".into(),
                    errors: vec!["email reference is not validated".into()],
                });
            }
            let message_id = artifact
                .value
                .get("message_id")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| ToolError::Execution("Email reference has no message_id".into()))?;
            let connection_id = artifact
                .value
                .get("connection_id")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| {
                    ToolError::Execution("Email reference has no connection_id".into())
                })?;
            if arguments
                .get("connection_id")
                .and_then(Value::as_str)
                .is_some_and(|provided| provided != connection_id)
            {
                return Err(ToolError::InvalidArguments {
                    tool_name: "google.email.get".into(),
                    errors: vec!["connection_id does not match the email reference".into()],
                });
            }
            arguments
                .as_object_mut()
                .expect("arguments cloned from object")
                .insert(
                    "connection_id".into(),
                    Value::String(connection_id.to_owned()),
                );
            message_id.to_owned()
        } else {
            args.get("message_id")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| ToolError::InvalidArguments {
                    tool_name: "google.email.get".into(),
                    errors: vec!["Provide either message_id or an email artifact reference".into()],
                })?
                .to_owned()
        };
        if !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(ToolError::InvalidArguments {
                tool_name: "google.email.get".into(),
                errors: vec!["message_id contains invalid characters".into()],
            });
        }
        let authorized = authorize(runtime, context, &arguments, false).await?;
        let token = access_token(runtime, &authorized).await?;
        let message = gmail_request(
            &token,
            Method::GET,
            &format!("messages/{id}"),
            &[("format", "full".into())],
            None,
        )
        .await?;
        let payload = message.get("payload").cloned().unwrap_or(Value::Null);
        let mut bodies = Vec::new();
        collect_plain_text(&payload, &mut bodies);
        let output = json!({
            "id": message.get("id"),
            "thread_id": message.get("threadId"),
            "snippet": message.get("snippet"),
            "internal_date": message.get("internalDate"),
            "headers": selected_headers(&message),
            "body_text": bodies.join("\n\n")
        });
        tracing::info!(audit_event="gmail_messages_read", operation="get", user_id=context.user_id.as_deref().unwrap_or("unknown"), connection_id=%authorized.connection.id, "Gmail message read");
        Ok(output.to_string())
    }
}

pub(crate) struct GmailModifyMessage {
    runtime: Option<GoogleCalendarRuntimeConfig>,
}
impl GmailModifyMessage {
    pub(crate) fn new(runtime: Option<GoogleCalendarRuntimeConfig>) -> Self {
        Self { runtime }
    }
}
#[async_trait]
impl Tool for GmailModifyMessage {
    async fn execute(&self, context: &ToolContext, args: Value) -> Result<String, ToolError> {
        let runtime = self
            .runtime
            .as_ref()
            .ok_or_else(|| ToolError::Configuration("Google OAuth is not configured.".into()))?;
        let id = args
            .get("message_id")
            .and_then(Value::as_str)
            .filter(|s| {
                !s.trim().is_empty()
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == 45 || b == 95)
            })
            .ok_or_else(|| ToolError::InvalidArguments {
                tool_name: "google.email.modify".into(),
                errors: vec!["message_id must be a non-empty Gmail message ID".into()],
            })?;
        let add = string_array(&args, "add_label_ids")?;
        let remove = string_array(&args, "remove_label_ids")?;
        if add.is_empty() && remove.is_empty() {
            return Err(ToolError::InvalidArguments {
                tool_name: "google.email.modify".into(),
                errors: vec!["Provide at least one label to add or remove.".into()],
            });
        }
        let authorized = authorize(runtime, context, &args, true).await?;
        let token = access_token(runtime, &authorized).await?;
        let result = gmail_request(
            &token,
            Method::POST,
            &format!("messages/{id}/modify"),
            &[],
            Some(json!({"addLabelIds": add, "removeLabelIds": remove})),
        )
        .await?;
        tracing::info!(audit_event="gmail_message_write", operation="modify_labels", user_id=context.user_id.as_deref().unwrap_or("unknown"), connection_id=%authorized.connection.id, "Gmail message labels modified");
        Ok(json!({"message_id": result.get("id"), "thread_id": result.get("threadId"), "label_ids": result.get("labelIds")}).to_string())
    }
}

pub(crate) struct GmailSendMessage {
    runtime: Option<GoogleCalendarRuntimeConfig>,
}
impl GmailSendMessage {
    pub(crate) fn new(runtime: Option<GoogleCalendarRuntimeConfig>) -> Self {
        Self { runtime }
    }
}
#[async_trait]
impl Tool for GmailSendMessage {
    async fn execute(&self, context: &ToolContext, args: Value) -> Result<String, ToolError> {
        let runtime = self
            .runtime
            .as_ref()
            .ok_or_else(|| ToolError::Configuration("Google OAuth is not configured.".into()))?;
        let to = args
            .get("to")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| ToolError::InvalidArguments {
                tool_name: "google.email.send".into(),
                errors: vec!["to must be a non-empty email address".into()],
            })?;
        let subject = args.get("subject").and_then(Value::as_str).unwrap_or("");
        let body = args
            .get("body")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| ToolError::InvalidArguments {
                tool_name: "google.email.send".into(),
                errors: vec!["body must be non-empty".into()],
            })?;
        if to.contains('\r')
            || to.contains('\n')
            || subject.contains('\r')
            || subject.contains('\n')
            || to.len() > 320
            || subject.len() > 998
            || body.len() > 1_000_000
        {
            return Err(ToolError::InvalidArguments { tool_name: "google.email.send".into(), errors: vec!["Email address or subject contains invalid header characters, or the message exceeds size limits.".into()] });
        }
        let authorized = authorize(runtime, context, &args, true).await?;
        if !authorized
            .connection
            .granted_scopes
            .iter()
            .any(|scope| scope == "https://www.googleapis.com/auth/gmail.send")
        {
            return Err(ToolError::Execution(
                "The selected Google account has not granted Gmail send permission.".into(),
            ));
        }
        let token = access_token(runtime, &authorized).await?;
        let raw_message = format!(
            "To: {to}\r\nSubject: {subject}\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=UTF-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n{body}"
        );
        let raw = URL_SAFE_NO_PAD.encode(raw_message.as_bytes());
        let result = gmail_request(
            &token,
            Method::POST,
            "messages/send",
            &[],
            Some(json!({"raw": raw})),
        )
        .await?;
        tracing::info!(audit_event="gmail_message_write", operation="send", user_id=context.user_id.as_deref().unwrap_or("unknown"), connection_id=%authorized.connection.id, "Gmail message sent");
        Ok(json!({"message_id": result.get("id"), "thread_id": result.get("threadId"), "status": "sent"}).to_string())
    }
}

fn string_array(args: &Value, name: &str) -> Result<Vec<String>, ToolError> {
    let Some(value) = args.get(name) else {
        return Ok(Vec::new());
    };
    let Some(values) = value.as_array() else {
        return Err(ToolError::InvalidArguments {
            tool_name: "google.email.modify".into(),
            errors: vec![format!("{name} must be an array of strings")],
        });
    };
    values
        .iter()
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| ToolError::InvalidArguments {
                    tool_name: "google.email.modify".into(),
                    errors: vec![format!("{name} must contain only strings")],
                })
        })
        .collect()
}
fn has_eme_gmail_access(scopes: &[String], write: bool) -> bool {
    if write {
        scopes.iter().any(|scope| scope == "eme:gmail:read_write")
    } else {
        scopes
            .iter()
            .any(|scope| scope == "eme:gmail:read_only" || scope == "eme:gmail:read_write")
    }
}

fn selected_headers(message: &Value) -> Value {
    let mut out = serde_json::Map::new();
    if let Some(headers) = message
        .pointer("/payload/headers")
        .and_then(Value::as_array)
    {
        for header in headers {
            let name = header.get("name").and_then(Value::as_str).unwrap_or("");
            if ["from", "to", "cc", "subject", "date"]
                .iter()
                .any(|key| name.eq_ignore_ascii_case(key))
            {
                if let Some(value) = header.get("value").and_then(Value::as_str) {
                    out.insert(name.to_ascii_lowercase(), Value::String(value.to_owned()));
                }
            }
        }
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;

    #[test]
    fn decodes_plain_text_from_nested_mime_parts() {
        let encoded = URL_SAFE_NO_PAD.encode("Hello from Gmail");
        let payload = json!({
            "mimeType": "multipart/alternative",
            "parts": [
                {"mimeType": "text/html", "body": {"data": URL_SAFE_NO_PAD.encode("<p>ignored</p>")}},
                {"mimeType": "text/plain", "body": {"data": encoded}}
            ]
        });
        let mut bodies = Vec::new();
        collect_plain_text(&payload, &mut bodies);
        assert_eq!(bodies, vec!["Hello from Gmail"]);
    }

    #[test]
    fn read_only_eme_permission_never_allows_gmail_writes() {
        let read_only = vec![
            "eme:gmail:read_only".to_owned(),
            "https://www.googleapis.com/auth/gmail.modify".to_owned(),
            "https://www.googleapis.com/auth/gmail.send".to_owned(),
        ];
        assert!(has_eme_gmail_access(&read_only, false));
        assert!(!has_eme_gmail_access(&read_only, true));

        let read_write = vec!["eme:gmail:read_write".to_owned()];
        assert!(has_eme_gmail_access(&read_write, false));
        assert!(has_eme_gmail_access(&read_write, true));
    }

    #[test]
    fn extracts_only_selected_message_headers() {
        let message = json!({"payload":{"headers":[
            {"name":"From","value":"sender@example.com"},
            {"name":"Subject","value":"Hello"},
            {"name":"X-Internal","value":"not exposed"}
        ]}});
        let headers = selected_headers(&message);
        assert_eq!(headers["from"], "sender@example.com");
        assert_eq!(headers["subject"], "Hello");
        assert!(headers.get("x-internal").is_none());
    }
}

fn collect_plain_text(part: &Value, output: &mut Vec<String>) {
    if part.get("mimeType").and_then(Value::as_str) == Some("text/plain") {
        if let Some(data) = part.pointer("/body/data").and_then(Value::as_str) {
            if let Ok(bytes) = URL_SAFE_NO_PAD.decode(data) {
                if let Ok(text) = String::from_utf8(bytes) {
                    if !text.trim().is_empty() {
                        output.push(text);
                    }
                }
            }
        }
    }
    if let Some(parts) = part.get("parts").and_then(Value::as_array) {
        for child in parts {
            collect_plain_text(child, output);
        }
    }
}
