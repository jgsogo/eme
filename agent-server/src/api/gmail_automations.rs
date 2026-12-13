//! User-owned Gmail polling settings and message-trigger filters.

use actix_web::{
    HttpRequest, HttpResponse, Responder, Scope, delete, get, post,
    web::{self, Data, Json, Path, Query},
};
use agent_storage::{FileUserIdentityStore, UserIdentityStore};
use serde::Deserialize;
use std::str::FromStr;
use uuid::Uuid;

use super::types::AgentCatalog;
use crate::{GmailAutomationStore, GmailEmailFilter, auth::TelegramAuth};

#[derive(Deserialize)]
struct AutomationQuery {
    connection_id: Option<String>,
}
#[derive(Deserialize)]
struct IntervalRequest {
    connection_id: String,
    interval_seconds: u64,
}
#[derive(Deserialize)]
struct FilterRequest {
    id: Option<Uuid>,
    connection_id: String,
    name: String,
    #[serde(default)]
    query: String,
    agent: String,
    prompt: String,
    #[serde(default = "enabled")]
    enabled: bool,
}
fn enabled() -> bool {
    true
}

fn user_id(
    request: &HttpRequest,
    auth: &TelegramAuth,
    identities: &FileUserIdentityStore,
) -> Result<String, HttpResponse> {
    let owner = auth
        .owner_for_request(request)
        .ok_or_else(|| HttpResponse::Unauthorized().finish())?;
    let subject = owner
        .strip_prefix("telegram:")
        .filter(|v| !v.is_empty())
        .ok_or_else(|| HttpResponse::Unauthorized().finish())?;
    let identity = identities
        .find_identity("telegram", subject)
        .map_err(|_| HttpResponse::InternalServerError().finish())?
        .ok_or_else(|| HttpResponse::Unauthorized().finish())?;
    Ok(identity.user_id.to_string())
}

#[get("")]
async fn list(
    request: HttpRequest,
    auth: Data<TelegramAuth>,
    identities: Data<std::sync::Arc<FileUserIdentityStore>>,
    store: Data<GmailAutomationStore>,
    query: Query<AutomationQuery>,
) -> impl Responder {
    let user = match user_id(&request, &auth, &identities) {
        Ok(v) => v,
        Err(r) => return r,
    };
    if let Some(connection) = query.connection_id.as_deref() {
        let account = match store.account(&user, connection) {
            Ok(v) => v,
            Err(_) => return HttpResponse::InternalServerError().finish(),
        };
        let filters = match store.list_filters(&user, connection) {
            Ok(v) => v,
            Err(_) => return HttpResponse::InternalServerError().finish(),
        };
        HttpResponse::Ok().json(serde_json::json!({"account":account,"filters":filters}))
    } else {
        match store.list_accounts(&user) {
            Ok(accounts) => HttpResponse::Ok().json(serde_json::json!({"accounts":accounts})),
            Err(_) => HttpResponse::InternalServerError().finish(),
        }
    }
}

#[post("/settings")]
async fn update_settings(
    request: HttpRequest,
    auth: Data<TelegramAuth>,
    identities: Data<std::sync::Arc<FileUserIdentityStore>>,
    store: Data<GmailAutomationStore>,
    body: Json<IntervalRequest>,
) -> impl Responder {
    let user = match user_id(&request, &auth, &identities) {
        Ok(v) => v,
        Err(r) => return r,
    };
    if body.connection_id.trim().is_empty() {
        return HttpResponse::BadRequest().body("connection_id is required");
    }
    match store.set_interval(&user, &body.connection_id, body.interval_seconds) {
        Ok(account) => HttpResponse::Ok().json(account),
        Err(error) => HttpResponse::BadRequest().body(error),
    }
}

#[post("/filters")]
async fn save_filter(
    request: HttpRequest,
    auth: Data<TelegramAuth>,
    identities: Data<std::sync::Arc<FileUserIdentityStore>>,
    store: Data<GmailAutomationStore>,
    catalog: Data<AgentCatalog>,
    body: Json<FilterRequest>,
) -> impl Responder {
    let user = match user_id(&request, &auth, &identities) {
        Ok(v) => v,
        Err(r) => return r,
    };
    if body.connection_id.trim().is_empty() {
        return HttpResponse::BadRequest().body("connection_id is required");
    }
    let Some(agent) = catalog.list().iter().find(|agent| agent.name == body.agent) else {
        return HttpResponse::BadRequest().body("Unknown agent");
    };
    if !agent.tools.iter().any(|tool| tool == "google.email.get") {
        return HttpResponse::BadRequest()
            .body("The selected agent must have the google.email.get tool enabled to process email artifacts.");
    }
    let filter = GmailEmailFilter {
        id: body.id.unwrap_or_else(Uuid::new_v4),
        user_id: user.clone(),
        connection_id: body.connection_id.clone(),
        name: body.name.clone(),
        query: body.query.clone(),
        agent: body.agent.clone(),
        prompt: body.prompt.clone(),
        enabled: body.enabled,
    };
    match store.save_filter(&user, &body.connection_id, filter) {
        Ok(filter) => HttpResponse::Ok().json(filter),
        Err(error) => HttpResponse::BadRequest().body(error),
    }
}

#[delete("/filters/{id}")]
async fn remove_filter(
    request: HttpRequest,
    auth: Data<TelegramAuth>,
    identities: Data<std::sync::Arc<FileUserIdentityStore>>,
    store: Data<GmailAutomationStore>,
    path: Path<String>,
    query: Query<AutomationQuery>,
) -> impl Responder {
    let user = match user_id(&request, &auth, &identities) {
        Ok(v) => v,
        Err(r) => return r,
    };
    let Some(connection) = query.connection_id.as_deref() else {
        return HttpResponse::BadRequest().body("connection_id is required");
    };
    let id = match Uuid::from_str(&path) {
        Ok(v) => v,
        Err(_) => return HttpResponse::BadRequest().body("Invalid filter ID"),
    };
    match store.delete_filter(&user, connection, id) {
        Ok(true) => HttpResponse::NoContent().finish(),
        Ok(false) => HttpResponse::NotFound().finish(),
        Err(_) => HttpResponse::InternalServerError().finish(),
    }
}

pub fn gmail_automations_api() -> Scope {
    web::scope("/gmail/automations")
        .service(list)
        .service(update_settings)
        .service(save_filter)
        .service(remove_filter)
}
