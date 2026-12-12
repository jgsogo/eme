//! Orchestration and lifecycle management for concurrent agent runs.
//!
//! This crate owns run submission, worker coordination, cancellation,
//! supervision, and event routing. Task definitions and scheduling live in
//! the dedicated `tasks-tool` crate.

mod authorized_google_calendar;
mod family;
mod google_calendar_access;
mod google_calendar_access_error;
mod manager;
mod run;
mod runtime_executor;
mod trusted_context;

pub use authorized_google_calendar::AuthorizedGoogleCalendar;
pub use family::{FamilyService, FamilyServiceError};
pub use google_calendar_access::GoogleCalendarAccessService;
pub use google_calendar_access_error::GoogleCalendarAccessError;
pub use manager::{
    CancelRunError, CancelRunOutcome, ExecutionOutcome, ExecutionReport, RunExecutor, RunManager,
    RunManagerConfigError, SubmitRunError,
};
pub use run::{InvalidRunTransition, Run, RunEvent, RunEventKind, RunId, RunStatus};
pub use runtime_executor::{AgentRuntimeExecutor, AgentRuntimeResolver, ResolvedAgent};

pub use trusted_context::{rebuild_tool_context, resolve_user_owner};
