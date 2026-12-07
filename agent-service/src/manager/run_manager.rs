//! Coordinates run admission, bounded execution, cancellation, and durable history.

use agent_artifacts::Artifact;
use agent_metering::{ModelPricing, UsageRecord};

use super::{
    CancelRunError, CancelRunOutcome, ExecutionOutcome, ExecutionReport, ManagedRun, RunExecutor,
    RunManagerConfigError, SubmitRunError,
};
use crate::{Run, RunEvent, RunEventKind, RunId, RunStatus};
use agent_runtime::{
    CancellationToken, CheckpointAccess, CheckpointRecovery, CheckpointSink, EventSink, Message,
    PendingToolCall, RunEventKind as RuntimeRunEventKind, RuntimeCheckpoint, ToolContext,
    inspect_checkpoint,
};
use agent_storage::{ExecutionStore, StoredMessage, StoredRun, StoredRunEvent, StoredRunStatus};
use chrono::{DateTime, Utc};
use std::{
    collections::HashMap,
    str::FromStr,
    sync::{Arc, RwLock},
    time::SystemTime,
};
use tokio::sync::{Mutex, broadcast, mpsc};
use tracing::{error, info};
use uuid::Uuid;

/// Coordinates run admission, in-memory state, and bounded execution.
#[derive(Clone)]
pub struct RunManager {
    runs: Arc<Mutex<HashMap<RunId, ManagedRun>>>,
    sender: mpsc::Sender<RunId>,
    persistence: Arc<RwLock<Option<Arc<dyn ExecutionStore>>>>,
    event_sender: broadcast::Sender<(RunId, RunEvent)>,
}

impl RunManager {
    /// Creates an in-memory manager. Use `with_storage` to enable durability.
    pub fn new(
        executor: Arc<dyn RunExecutor>,
        max_concurrent_runs: usize,
        max_queued_runs: usize,
    ) -> Result<Self, RunManagerConfigError> {
        if max_concurrent_runs == 0 {
            return Err(RunManagerConfigError::ZeroConcurrency);
        }
        if max_queued_runs == 0 {
            return Err(RunManagerConfigError::ZeroQueueCapacity);
        }

        let runs = Arc::new(Mutex::new(HashMap::<RunId, ManagedRun>::new()));
        let persistence: Arc<RwLock<Option<Arc<dyn ExecutionStore>>>> = Arc::new(RwLock::new(None));
        let (event_sender, _) = broadcast::channel(512);
        let (sender, receiver) = mpsc::channel(max_queued_runs);
        let receiver = Arc::new(Mutex::new(receiver));

        for _ in 0..max_concurrent_runs {
            let runs = Arc::clone(&runs);
            let receiver = Arc::clone(&receiver);
            let executor = Arc::clone(&executor);
            let persistence = Arc::clone(&persistence);

            tokio::spawn(async move {
                loop {
                    let run_id = {
                        let mut receiver = receiver.lock().await;
                        receiver.recv().await
                    };
                    let Some(run_id) = run_id else { break };

                    let (
                        run,
                        cancellation,
                        history,
                        context,
                        message_offset,
                        resume_checkpoint,
                        started_event,
                    ) = {
                        let mut runs = runs.lock().await;
                        let Some(entry) = runs.get_mut(&run_id) else {
                            continue;
                        };
                        if entry.run.mark_running().is_err() {
                            continue;
                        }
                        entry.record(RunEventKind::Started);
                        (
                            entry.run.clone(),
                            entry.cancellation.clone(),
                            entry.history.clone(),
                            entry.context.clone(),
                            entry.message_offset,
                            entry.resume_checkpoint.clone(),
                            entry
                                .events
                                .last()
                                .cloned()
                                .expect("started event was recorded"),
                        )
                    };

                    if let Some(storage) = current_storage(&persistence)
                        && let Err(storage_error) =
                            persist_snapshot_and_event(storage.as_ref(), &run, &started_event).await
                    {
                        error!(run_id = %run_id, %storage_error, "failed to persist run start");
                    }

                    let mut context = context;
                    if let Some(storage) = current_storage(&persistence) {
                        context.checkpoints = Some(CheckpointAccess::new(Arc::new(
                            StorageCheckpointSink(storage),
                        )));
                    }

                    info!(run_id = %run.id, agent = %run.agent, "agent run started");
                    let (event_sender, mut event_receiver) = mpsc::unbounded_channel();
                    let event_sink: Arc<dyn EventSink> =
                        Arc::new(RuntimeEventChannel(event_sender));
                    // Do not rely on every executor/tool implementation to
                    // cooperate with the token. Dropping the execution future
                    // here guarantees that cancellation stops the active work.
                    let cancellation_signal = cancellation.clone();
                    let cancellation_requested = async {
                        while !cancellation_signal.is_cancelled() {
                            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                        }
                    };
                    tokio::pin!(cancellation_requested);
                    let execution = if let Some(checkpoint) = resume_checkpoint {
                        executor.resume(
                            checkpoint,
                            run.agent.clone(),
                            context,
                            cancellation,
                            event_sink,
                        )
                    } else {
                        executor.execute_with_event_sink(
                            run.id,
                            run.agent.clone(),
                            run.input.clone(),
                            history,
                            context,
                            cancellation,
                            event_sink,
                        )
                    };
                    tokio::pin!(execution);
                    let mut events_open = true;
                    let result = loop {
                        tokio::select! {
                            _ = &mut cancellation_requested => {
                                break Ok(ExecutionReport {
                                    outcome: ExecutionOutcome::Cancelled,
                                    runtime_events: Vec::new(),
                                    messages: None,
                                    artifacts: Vec::new(),
                                });
                            }
                            runtime_event = event_receiver.recv(), if events_open => {
                                match runtime_event {
                                    Some(event) => persist_runtime_event(
                                        &runs, &persistence, run_id, &event
                                    ).await,
                                    None => events_open = false,
                                }
                            }
                            result = &mut execution => break result,
                        }
                    };
                    // Drain events emitted immediately before the executor returned.
                    while let Ok(event) = event_receiver.try_recv() {
                        persist_runtime_event(&runs, &persistence, run_id, &event).await;
                    }
                    // Executors using the default adapter may only return a batch.
                    if let Ok(report) = &result {
                        for event in &report.runtime_events {
                            persist_runtime_event(&runs, &persistence, run_id, event).await;
                        }
                    }

                    let persisted = {
                        let mut runs = runs.lock().await;
                        if let Some(entry) = runs.get_mut(&run_id) {
                            if entry.run.status != RunStatus::Running {
                                None
                            } else {
                                if let Ok(report) = &result {
                                    if let Some(messages) = &report.messages {
                                        entry.history = messages.clone();
                                    }
                                    if matches!(&report.outcome, ExecutionOutcome::Completed(_)) {
                                        entry.artifacts = report.artifacts.clone();
                                    }
                                }
                                let event = match result {
                                    Ok(ExecutionReport {
                                        outcome: ExecutionOutcome::Completed(response),
                                        ..
                                    }) => {
                                        let _ = entry.run.complete(response);
                                        RunEventKind::Completed
                                    }
                                    Ok(ExecutionReport {
                                        outcome: ExecutionOutcome::Cancelled,
                                        ..
                                    }) => {
                                        let _ = entry.run.cancel();
                                        RunEventKind::Cancelled
                                    }
                                    Ok(ExecutionReport {
                                        outcome: ExecutionOutcome::TimedOut,
                                        ..
                                    }) => {
                                        let _ = entry.run.time_out();
                                        RunEventKind::TimedOut
                                    }
                                    Ok(ExecutionReport {
                                        outcome: ExecutionOutcome::MaxIterationsReached,
                                        ..
                                    }) => {
                                        let _ = entry.run.reach_max_iterations();
                                        RunEventKind::MaxIterationsReached
                                    }
                                    Ok(ExecutionReport {
                                        outcome: ExecutionOutcome::Failed(error),
                                        ..
                                    }) => {
                                        let _ = entry.run.fail(error);
                                        RunEventKind::Failed
                                    }
                                    Err(error) => {
                                        let _ = entry.run.fail(error);
                                        RunEventKind::Failed
                                    }
                                };
                                let terminal_event = entry.next_event(event);
                                info!(run_id = %run_id, agent = %entry.run.agent, status = ?entry.run.status, "agent run finished");
                                Some((
                                    entry.run.clone(),
                                    terminal_event,
                                    entry.history.clone(),
                                    entry.persisted_message_count,
                                ))
                            }
                        } else {
                            None
                        }
                    };

                    if let Some((mut snapshot, mut terminal_event, messages, message_count)) =
                        persisted
                    {
                        if let Some(storage) = current_storage(&persistence) {
                            // Persist the transcript before making the terminal event visible.
                            // The event is the browser's signal that reconciliation can finish.
                            let mut persistence_error = None;
                            if let (Some(mut next_sequence), Some(conversation_id)) =
                                (message_count, snapshot.conversation_id)
                            {
                                for message in messages.into_iter().skip(message_offset) {
                                    let stored = StoredMessage {
                                        conversation_id,
                                        run_id: Some(run_id.as_uuid()),
                                        sequence: next_sequence,
                                        message,
                                        created_at: Utc::now(),
                                    };
                                    match storage.append_message(stored).await {
                                        Ok(()) => next_sequence += 1,
                                        Err(storage_error) => {
                                            persistence_error = Some(format!(
                                                "failed to persist conversation message: {storage_error}"
                                            ));
                                            break;
                                        }
                                    }
                                }
                            }

                            if persistence_error.is_none()
                                && let Err(storage_error) =
                                    storage.update_run(to_stored_run(&snapshot)).await
                            {
                                persistence_error = Some(format!(
                                    "failed to persist terminal run state: {storage_error}"
                                ));
                            }
                            if persistence_error.is_none()
                                && let Err(storage_error) = storage
                                    .append_event(to_stored_event(run_id, &terminal_event))
                                    .await
                            {
                                persistence_error = Some(format!(
                                    "failed to persist terminal run event: {storage_error}"
                                ));
                            }

                            // Keep the response on the run record so clients can recover it
                            // if the conversation write fails. Never report that as success.
                            if let Some(message) = persistence_error {
                                error!(run_id = %run_id, error = %message, "failed to persist final run transcript");
                                snapshot.status = RunStatus::Failed;
                                snapshot.error = Some(message);
                                snapshot.finished_at = Some(SystemTime::now());
                                terminal_event.kind = RunEventKind::Failed;
                                terminal_event.occurred_at = SystemTime::now();
                                if let Err(storage_error) =
                                    storage.update_run(to_stored_run(&snapshot)).await
                                {
                                    error!(run_id = %run_id, %storage_error, "failed to persist failed run state");
                                }
                                if let Err(storage_error) = storage
                                    .append_event(to_stored_event(run_id, &terminal_event))
                                    .await
                                {
                                    error!(run_id = %run_id, sequence = terminal_event.sequence, %storage_error, "failed to persist failed run event");
                                }
                            }
                        }

                        let mut runs = runs.lock().await;
                        if let Some(entry) = runs.get_mut(&run_id) {
                            entry.run = snapshot;
                            entry.publish_event(terminal_event);
                        }
                    }
                }
            });
        }

        Ok(Self {
            runs,
            sender,
            persistence,
            event_sender,
        })
    }

    /// Enables durable run, event, and conversation-message persistence.
    pub fn with_storage(self, storage: Arc<dyn ExecutionStore>) -> Self {
        // Workers share this slot, so attaching storage immediately after
        // construction is safe before the manager is handed to request handlers.
        // No work should be submitted before this builder is called.
        let mut guard = self
            .persistence
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = Some(storage);
        drop(guard);
        self
    }

    pub async fn submit(
        &self,
        agent: impl Into<String>,
        input: impl Into<String>,
        history: Vec<Message>,
        context: ToolContext,
    ) -> Result<RunId, SubmitRunError> {
        self.submit_inner(agent, input, history, context, None)
            .await
    }

    async fn submit_inner(
        &self,
        agent: impl Into<String>,
        input: impl Into<String>,
        history: Vec<Message>,
        mut context: ToolContext,
        task_id: Option<Uuid>,
    ) -> Result<RunId, SubmitRunError> {
        // Reserve queue capacity before touching durable state. This avoids
        // leaving a persisted queued run behind when admission is rejected.
        let permit = self
            .sender
            .try_reserve()
            .map_err(|_| SubmitRunError::QueueFull)?;
        let mut run = Run::new(agent, input);
        let run_id = run.id;
        let storage = current_storage(&self.persistence);
        let conversation_id = if storage.is_some() {
            context
                .conversation_id
                .as_deref()
                .map(Uuid::from_str)
                .transpose()
                .map_err(|error| {
                    SubmitRunError::Storage(format!("invalid conversation identifier: {error}"))
                })?
        } else {
            None
        };
        run.conversation_id = conversation_id;
        context.run_id = Some(run_id.as_uuid());
        let mut persisted_message_count = None;
        if let Some(storage) = storage {
            if let Some(conversation_id) = conversation_id {
                let existing = storage
                    .list_messages(conversation_id)
                    .await
                    .map_err(|error| SubmitRunError::Storage(error.to_string()))?;
                if existing.len() != history.len() {
                    return Err(SubmitRunError::Storage(format!(
                        "conversation history mismatch: storage has {} messages but caller supplied {}",
                        existing.len(),
                        history.len()
                    )));
                }
                // Compare the exact structured transcript, not only its length.
                for (stored, supplied) in existing.iter().zip(&history) {
                    let left = serde_json::to_value(&stored.message)
                        .map_err(|error| SubmitRunError::Storage(error.to_string()))?;
                    let right = serde_json::to_value(supplied)
                        .map_err(|error| SubmitRunError::Storage(error.to_string()))?;
                    if left != right {
                        return Err(SubmitRunError::Storage(
                            "conversation history differs from durable history; reload before continuing".into()
                        ));
                    }
                }
                persisted_message_count = Some(existing.len() as u64 + 1);
            }

            storage
                .insert_run(to_stored_run(&run))
                .await
                .map_err(|error| SubmitRunError::Storage(error.to_string()))?;
            if let Some(task_id) = task_id {
                storage
                    .associate_task_run(task_id, run_id.as_uuid())
                    .await
                    .map_err(|error| SubmitRunError::Storage(error.to_string()))?;
            }
            storage
                .append_event(to_stored_event(run_id, &queued_event()))
                .await
                .map_err(|error| SubmitRunError::Storage(error.to_string()))?;
            if let Some(conversation_id) = conversation_id {
                storage
                    .append_message(StoredMessage {
                        conversation_id,
                        run_id: Some(run_id.as_uuid()),
                        sequence: persisted_message_count.unwrap() - 1,
                        message: Message::User {
                            content: run.input.clone(),
                        },
                        created_at: Utc::now(),
                    })
                    .await
                    .map_err(|error| SubmitRunError::Storage(error.to_string()))?;
            }
        }

        let initial_event = queued_event();
        self.runs.lock().await.insert(
            run_id,
            ManagedRun {
                run,
                cancellation: CancellationToken::new(),
                events: vec![initial_event.clone()],
                message_offset: history.len() + 1,
                history,
                artifacts: Vec::new(),
                context,
                persisted_message_count,
                resume_checkpoint: None,
                event_sender: self.event_sender.clone(),
            },
        );
        let _ = self.event_sender.send((run_id, initial_event));
        permit.send(run_id);
        info!(run_id = %run_id, "agent conversation run queued");
        Ok(run_id)
    }

    /// Submits an execution on behalf of a scheduled task and records the
    /// task/run association before returning the run identifier.
    pub async fn submit_for_task(
        &self,
        task_id: Uuid,
        agent: impl Into<String>,
        input: impl Into<String>,
        history: Vec<Message>,
        context: ToolContext,
    ) -> Result<RunId, SubmitRunError> {
        if current_storage(&self.persistence).is_none() {
            return Err(SubmitRunError::Storage(
                "execution storage is not configured".into(),
            ));
        }
        self.submit_inner(agent, input, history, context, Some(task_id))
            .await
    }

    pub async fn cancel(&self, run_id: RunId) -> Result<CancelRunOutcome, CancelRunError> {
        let active = {
            let mut runs = self.runs.lock().await;
            if let Some(entry) = runs.get_mut(&run_id) {
                let outcome = match entry.run.status {
                    RunStatus::Queued => {
                        entry.cancellation.cancel();
                        entry.run.cancel().expect("queued run can be cancelled");
                        entry.record(RunEventKind::Cancelled);
                        let snapshot = entry.run.clone();
                        let event = entry.events.last().cloned().unwrap();
                        Some((CancelRunOutcome::CancelledBeforeStart, snapshot, event))
                    }
                    RunStatus::Running => {
                        if entry.cancellation.is_cancelled() {
                            return Ok(CancelRunOutcome::AlreadyRequested);
                        }
                        entry.cancellation.cancel();
                        return Ok(CancelRunOutcome::Requested);
                    }
                    _ => return Ok(CancelRunOutcome::AlreadyFinished),
                };
                outcome
            } else {
                None
            }
        };

        if let Some((outcome, snapshot, event)) = active {
            if let Some(storage) = current_storage(&self.persistence) {
                persist_snapshot_and_event(storage.as_ref(), &snapshot, &event)
                    .await
                    .map_err(|error| CancelRunError::Storage(error.to_string()))?;
            }
            return Ok(outcome);
        }

        // A process restart discards all in-memory cancellation tokens and
        // workers, but leaves the durable run snapshot behind. Such a run is
        // not executing anymore and can be safely moved to a terminal state.
        let storage = current_storage(&self.persistence).ok_or(CancelRunError::NotFound)?;
        let Some(stored) = storage
            .get_run(run_id.as_uuid())
            .await
            .map_err(|error| CancelRunError::Storage(error.to_string()))?
        else {
            return Err(CancelRunError::NotFound);
        };
        let outcome = match stored.status {
            StoredRunStatus::Queued => CancelRunOutcome::CancelledBeforeStart,
            StoredRunStatus::Running => CancelRunOutcome::Requested,
            _ => return Ok(CancelRunOutcome::AlreadyFinished),
        };
        recover_interrupted_run(storage.as_ref(), stored)
            .await
            .map_err(|error| CancelRunError::Storage(error.to_string()))?;
        Ok(outcome)
    }

    /// Cancels every active execution belonging to a conversation and waits
    /// until its worker has observed cancellation before returning.
    pub async fn cancel_conversation(&self, conversation_id: Uuid) -> Result<(), String> {
        let runs = self.list().await;
        let active = runs
            .into_iter()
            .filter(|run| {
                run.conversation_id == Some(conversation_id)
                    && matches!(run.status, RunStatus::Queued | RunStatus::Running)
            })
            .map(|run| run.id)
            .collect::<Vec<_>>();

        for run_id in &active {
            self.cancel(*run_id)
                .await
                .map_err(|error| error.to_string())?;
        }

        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                let mut unfinished = false;
                for run_id in &active {
                    if self.get(*run_id).await.is_some_and(|run| {
                        matches!(run.status, RunStatus::Queued | RunStatus::Running)
                    }) {
                        unfinished = true;
                        break;
                    }
                }
                if !unfinished {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .map_err(|_| "timed out waiting for conversation runs to stop".to_owned())
    }

    /// Returns a bounded newest-first page of runs and the persisted total.
    pub async fn list_page(&self, offset: u64, limit: u64) -> Result<(Vec<Run>, u64), String> {
        let in_memory = self
            .runs
            .lock()
            .await
            .values()
            .map(|entry| (entry.run.id.as_uuid(), entry.run.clone()))
            .collect::<HashMap<_, _>>();
        let mut result = if let Some(storage) = current_storage(&self.persistence) {
            let stored = storage
                .list_runs_page(offset, limit)
                .await
                .map_err(|error| error.to_string())?;
            let total = storage
                .count_runs()
                .await
                .map_err(|error| error.to_string())?;
            let mut page = Vec::with_capacity(stored.len());
            for run in stored {
                page.push(
                    in_memory
                        .get(&run.id)
                        .cloned()
                        .unwrap_or_else(|| from_stored_run(run)),
                );
            }
            (page, total)
        } else {
            let mut runs = in_memory.into_values().collect::<Vec<_>>();
            runs.sort_by_key(|run| std::cmp::Reverse(run.created_at));
            let total = runs.len() as u64;
            (
                runs.into_iter()
                    .skip(offset as usize)
                    .take(limit as usize)
                    .collect(),
                total,
            )
        };
        result
            .0
            .sort_by_key(|run| std::cmp::Reverse(run.created_at));
        Ok(result)
    }

    pub async fn list(&self) -> Vec<Run> {
        let mut by_id = HashMap::new();
        if let Some(storage) = current_storage(&self.persistence) {
            match storage.list_runs(None).await {
                Ok(stored) => {
                    for run in stored {
                        by_id.insert(run.id, from_stored_run(run));
                    }
                }
                Err(error) => error!(%error, "failed to load persisted runs"),
            }
        }
        for entry in self.runs.lock().await.values() {
            by_id.insert(entry.run.id.as_uuid(), entry.run.clone());
        }
        let mut result: Vec<_> = by_id.into_values().collect();
        result.sort_by_key(|run| std::cmp::Reverse(run.created_at));
        result
    }

    /// Subscribe to the manager-wide live event bus. Consumers filter by run ID
    /// and load the event snapshot after subscribing to avoid missing events.
    pub fn subscribe_events(&self) -> broadcast::Receiver<(RunId, RunEvent)> {
        self.event_sender.subscribe()
    }

    pub async fn events(&self, run_id: RunId) -> Option<Vec<RunEvent>> {
        if let Some(events) = self
            .runs
            .lock()
            .await
            .get(&run_id)
            .map(|entry| entry.events.clone())
        {
            return Some(events);
        }
        let storage = current_storage(&self.persistence)?;
        match storage.list_events(run_id.as_uuid(), None).await {
            Ok(events) => Some(events.into_iter().map(from_stored_event).collect()),
            Err(error) => {
                error!(run_id = %run_id, %error, "failed to load persisted run events");
                None
            }
        }
    }

    pub async fn get(&self, run_id: RunId) -> Option<Run> {
        if let Some(run) = self
            .runs
            .lock()
            .await
            .get(&run_id)
            .map(|entry| entry.run.clone())
        {
            return Some(run);
        }
        let storage = current_storage(&self.persistence)?;
        match storage.get_run(run_id.as_uuid()).await {
            Ok(Some(run)) => Some(from_stored_run(run)),
            Ok(None) => None,
            Err(error) => {
                error!(run_id = %run_id, %error, "failed to load persisted run");
                None
            }
        }
    }

    /// Requeues a durable run using its last validated checkpoint.
    ///
    /// The caller must reconstruct trusted identity and authorization context.
    /// A running run without a checkpoint, or a checkpoint with unresolved tool
    /// calls, is not resumed because an external side effect may be ambiguous.
    /// Returns transient structured outputs for a completed run.
    ///
    /// The caller must authorize access to the run before exposing these payloads.
    /// Outputs are intentionally not persisted in the run record.
    pub async fn artifacts(&self, run_id: RunId) -> Option<Vec<Artifact>> {
        self.runs
            .lock()
            .await
            .get(&run_id)
            .map(|entry| entry.artifacts.clone())
    }

    pub async fn resume(&self, run_id: RunId, mut context: ToolContext) -> Result<(), String> {
        let permit = self
            .sender
            .try_reserve()
            .map_err(|_| "run queue is full".to_owned())?;
        let storage = current_storage(&self.persistence)
            .ok_or_else(|| "execution storage is not configured".to_owned())?;

        // Keep the process-local claim locked until the run is inserted. This
        // prevents two callers on this manager from queueing the same run.
        let mut runs = self.runs.lock().await;
        if runs.contains_key(&run_id) {
            return Err("run is already managed by this process".into());
        }
        let stored = storage
            .get_run(run_id.as_uuid())
            .await
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "run was not found".to_owned())?;
        if !matches!(
            stored.status,
            StoredRunStatus::Queued | StoredRunStatus::Running
        ) {
            return Err("only queued or running runs can be resumed".into());
        }

        let context_conversation = context
            .conversation_id
            .as_deref()
            .map(Uuid::from_str)
            .transpose()
            .map_err(|error| format!("invalid conversation identifier: {error}"))?;
        if context_conversation != stored.conversation_id {
            return Err("trusted context does not match the run conversation".into());
        }
        context.run_id = Some(run_id.as_uuid());

        let stored_checkpoint = storage
            .get_checkpoint(run_id.as_uuid())
            .await
            .map_err(|error| error.to_string())?;
        let (history, message_offset, persisted_message_count, resume_checkpoint) = {
            if let Some(checkpoint) = stored_checkpoint {
                if checkpoint.run_id != run_id.as_uuid() {
                    return Err(
                        "stored checkpoint run identifier does not match the requested run".into(),
                    );
                }
                if tool_execution_after_checkpoint(
                    storage.as_ref(),
                    run_id.as_uuid(),
                    checkpoint.created_at,
                )
                .await?
                .is_some()
                {
                    return Err(
                        "a tool execution started after the latest checkpoint and requires intervention"
                            .into(),
                    );
                }
                let checkpoint = RuntimeCheckpoint {
                    run_id: checkpoint.run_id,
                    revision: checkpoint.revision,
                    schema_version: checkpoint.schema_version,
                    boundary: checkpoint.boundary,
                    payload: checkpoint.payload,
                    created_at: checkpoint.created_at,
                };
                let recovered = match inspect_checkpoint(&checkpoint)
                    .map_err(|error| error.to_string())?
                {
                    CheckpointRecovery::Resume(recovered) => recovered,
                    CheckpointRecovery::RequiresIntervention { .. } => {
                        return Err(
                            "checkpoint has unresolved tool calls and requires intervention".into(),
                        );
                    }
                };
                if recovered.run_id != run_id.as_uuid() {
                    return Err(
                        "checkpoint payload run identifier does not match the requested run".into(),
                    );
                }

                let mut persisted_count = None;
                if let Some(conversation_id) = stored.conversation_id {
                    let existing = storage
                        .list_messages(conversation_id)
                        .await
                        .map_err(|error| error.to_string())?;
                    if existing.len() > recovered.messages.len() {
                        return Err(
                            "durable conversation transcript is ahead of the checkpoint".into()
                        );
                    }
                    for (index, message) in existing.iter().enumerate() {
                        let durable = serde_json::to_value(&message.message)
                            .map_err(|error| error.to_string())?;
                        let checkpoint_message = serde_json::to_value(&recovered.messages[index])
                            .map_err(|error| error.to_string())?;
                        if durable != checkpoint_message {
                            return Err(
                                "durable conversation transcript does not match the checkpoint prefix"
                                    .into(),
                            );
                        }
                    }
                    let mut sequence = existing
                        .last()
                        .map(|message| message.sequence + 1)
                        .unwrap_or(0);
                    for message in recovered.messages.iter().skip(existing.len()) {
                        storage
                            .append_message(StoredMessage {
                                conversation_id,
                                run_id: Some(run_id.as_uuid()),
                                sequence,
                                message: message.clone(),
                                created_at: Utc::now(),
                            })
                            .await
                            .map_err(|error| error.to_string())?;
                        sequence += 1;
                    }
                    persisted_count = Some(recovered.messages.len() as u64);
                }
                let offset = recovered.messages.len();
                (
                    recovered.messages,
                    offset,
                    persisted_count,
                    Some(checkpoint),
                )
            } else {
                if stored.status == StoredRunStatus::Running {
                    return Err(
                        "running run has no safe checkpoint and requires intervention".into(),
                    );
                }
                if has_tool_execution_started(storage.as_ref(), run_id.as_uuid()).await? {
                    return Err(
                        "a tool execution started but no safe checkpoint exists; intervention is required"
                            .into(),
                    );
                }
                let (history, count) = if let Some(conversation_id) = stored.conversation_id {
                    let messages = storage
                        .list_messages(conversation_id)
                        .await
                        .map_err(|error| error.to_string())?;
                    let Some(Message::User { content }) =
                        messages.last().map(|message| &message.message)
                    else {
                        return Err("queued run has no persisted input message".into());
                    };
                    if content != &stored.input {
                        return Err("queued run input does not match the durable transcript".into());
                    }
                    let count = messages.len() as u64;
                    let history_len = messages.len().saturating_sub(1);
                    (
                        messages
                            .into_iter()
                            .take(history_len)
                            .map(|message| message.message)
                            .collect::<Vec<_>>(),
                        Some(count),
                    )
                } else {
                    (Vec::new(), None)
                };
                let offset = history.len() + 1;
                (history, offset, count, None)
            }
        };

        let mut run = from_stored_run(stored);
        run.status = RunStatus::Queued;
        run.started_at = None;
        run.finished_at = None;
        run.error = None;
        storage
            .update_run(to_stored_run(&run))
            .await
            .map_err(|error| error.to_string())?;

        let stored_events = storage
            .list_events(run_id.as_uuid(), None)
            .await
            .map_err(|error| error.to_string())?;
        let mut events = stored_events
            .into_iter()
            .map(from_stored_event)
            .collect::<Vec<_>>();
        if events.is_empty() {
            let event = queued_event();
            storage
                .append_event(to_stored_event(run_id, &event))
                .await
                .map_err(|error| error.to_string())?;
            events.push(event);
        }

        runs.insert(
            run_id,
            ManagedRun {
                run,
                cancellation: CancellationToken::new(),
                events,
                history,
                artifacts: Vec::new(),
                context,
                persisted_message_count,
                message_offset,
                resume_checkpoint,
                event_sender: self.event_sender.clone(),
            },
        );
        drop(runs);
        permit.send(run_id);
        info!(run_id = %run_id, "durable agent run queued for recovery");
        Ok(())
    }

    /// Inspects the latest durable checkpoint for a run without executing tools.
    ///
    /// The returned decision is advisory: callers must rebuild all trusted
    /// execution context from authenticated host state before attempting resume.
    /// A checkpoint never carries identity, authorization, model routing, or
    /// tool capabilities.
    pub async fn inspect_recovery(
        &self,
        run_id: RunId,
    ) -> Result<Option<CheckpointRecovery>, String> {
        let storage = current_storage(&self.persistence)
            .ok_or_else(|| "execution storage is not configured".to_owned())?;
        let Some(run) = storage
            .get_run(run_id.as_uuid())
            .await
            .map_err(|error| error.to_string())?
        else {
            return Ok(None);
        };
        if !matches!(
            run.status,
            StoredRunStatus::Queued | StoredRunStatus::Running
        ) {
            return Ok(None);
        }
        let Some(checkpoint) = storage
            .get_checkpoint(run_id.as_uuid())
            .await
            .map_err(|error| error.to_string())?
        else {
            return Ok(None);
        };
        if checkpoint.run_id != run_id.as_uuid() {
            return Err("stored checkpoint run identifier does not match the requested run".into());
        }
        let checkpoint = RuntimeCheckpoint {
            run_id: checkpoint.run_id,
            revision: checkpoint.revision,
            schema_version: checkpoint.schema_version,
            boundary: checkpoint.boundary,
            payload: checkpoint.payload,
            created_at: checkpoint.created_at,
        };
        let recovery = inspect_checkpoint(&checkpoint).map_err(|error| error.to_string())?;
        if let CheckpointRecovery::Resume(recovered) = &recovery
            && let Some(event) = tool_execution_after_checkpoint(
                storage.as_ref(),
                run_id.as_uuid(),
                checkpoint.created_at,
            )
            .await?
        {
            return Ok(Some(CheckpointRecovery::RequiresIntervention {
                run_id: run_id.as_uuid(),
                checkpoint_revision: recovered.checkpoint_revision,
                pending_tool_calls: vec![PendingToolCall {
                    id: format!("event-{}", event.sequence),
                    name: event.tool_name.unwrap_or_else(|| "unknown tool".to_owned()),
                }],
            }));
        }
        Ok(Some(recovery))
    }

    /// Lists the durable executions associated with one scheduled task.
    pub async fn task_runs(&self, task_id: Uuid) -> Result<Vec<Run>, String> {
        let Some(storage) = current_storage(&self.persistence) else {
            return Ok(Vec::new());
        };
        let stored = storage
            .list_task_runs(task_id)
            .await
            .map_err(|error| error.to_string())?;
        let mut by_id = stored
            .into_iter()
            .map(from_stored_run)
            .map(|run| (run.id.as_uuid(), run))
            .collect::<HashMap<_, _>>();
        for entry in self.runs.lock().await.values() {
            if by_id.contains_key(&entry.run.id.as_uuid()) {
                by_id.insert(entry.run.id.as_uuid(), entry.run.clone());
            }
        }
        let mut result = by_id.into_values().collect::<Vec<_>>();
        result.sort_by_key(|run| std::cmp::Reverse(run.created_at));
        Ok(result)
    }

    /// Lists only the newest executions for a task, with the durable total count.
    pub async fn task_runs_page(
        &self,
        task_id: Uuid,
        limit: u64,
    ) -> Result<(Vec<Run>, u64), String> {
        let Some(storage) = current_storage(&self.persistence) else {
            return Ok((Vec::new(), 0));
        };
        let (stored, total) = storage
            .list_task_runs_page(task_id, limit)
            .await
            .map_err(|error| error.to_string())?;
        let mut by_id = stored
            .into_iter()
            .map(from_stored_run)
            .map(|run| (run.id.as_uuid(), run))
            .collect::<HashMap<_, _>>();
        for entry in self.runs.lock().await.values() {
            if by_id.contains_key(&entry.run.id.as_uuid()) {
                by_id.insert(entry.run.id.as_uuid(), entry.run.clone());
            }
        }
        let mut result = by_id.into_values().collect::<Vec<_>>();
        result.sort_by_key(|run| std::cmp::Reverse(run.created_at));
        Ok((result, total))
    }

    /// Lists durable invocation usage, optionally restricted to one run.
    pub async fn usage_records(&self, run_id: Option<RunId>) -> Result<Vec<UsageRecord>, String> {
        let Some(storage) = current_storage(&self.persistence) else {
            return Ok(Vec::new());
        };
        storage
            .list_usage(run_id.map(|id| id.as_uuid()))
            .await
            .map_err(|error| error.to_string())
    }

    /// Lists all registered pricing versions for the dashboard catalogue.
    pub async fn pricing_catalog(&self) -> Result<Vec<ModelPricing>, String> {
        let Some(storage) = current_storage(&self.persistence) else {
            return Ok(Vec::new());
        };
        storage
            .list_all_pricing()
            .await
            .map_err(|error| error.to_string())
    }

    /// Registers an immutable pricing version for future cost calculations.
    pub async fn register_pricing(&self, pricing: ModelPricing) -> Result<(), String> {
        let Some(storage) = current_storage(&self.persistence) else {
            return Err("usage storage is not configured".into());
        };
        storage
            .insert_pricing(pricing)
            .await
            .map_err(|error| error.to_string())
    }

    /// Returns immutable pricing versions registered for one provider/model pair.
    pub async fn pricing_for(
        &self,
        provider: &str,
        model: &str,
    ) -> Result<Vec<ModelPricing>, String> {
        let Some(storage) = current_storage(&self.persistence) else {
            return Ok(Vec::new());
        };
        storage
            .list_pricing(provider, model)
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn history(&self, run_id: RunId) -> Option<Vec<Message>> {
        if let Some(history) = self
            .runs
            .lock()
            .await
            .get(&run_id)
            .map(|entry| entry.history.clone())
        {
            return Some(history);
        }
        let storage = current_storage(&self.persistence)?;
        let run = storage.get_run(run_id.as_uuid()).await.ok()??;
        let conversation_id = run.conversation_id?;
        storage
            .list_messages(conversation_id)
            .await
            .ok()
            .map(|messages| {
                messages
                    .into_iter()
                    .map(|message| message.message)
                    .collect()
            })
    }
}

struct StorageCheckpointSink(Arc<dyn ExecutionStore>);

#[async_trait::async_trait]
impl CheckpointSink for StorageCheckpointSink {
    async fn save_checkpoint(&self, checkpoint: RuntimeCheckpoint) -> Result<(), String> {
        self.0
            .save_checkpoint(agent_storage::ExecutionCheckpoint {
                run_id: checkpoint.run_id,
                revision: checkpoint.revision,
                schema_version: checkpoint.schema_version,
                boundary: checkpoint.boundary,
                payload: checkpoint.payload,
                created_at: checkpoint.created_at,
            })
            .await
            .map_err(|error| error.to_string())
    }
}

struct RuntimeEventChannel(mpsc::UnboundedSender<agent_runtime::RunEvent>);

impl EventSink for RuntimeEventChannel {
    fn emit(&self, event: &agent_runtime::RunEvent) {
        let _ = self.0.send(event.clone());
    }
}

async fn persist_runtime_event(
    runs: &Arc<Mutex<HashMap<RunId, ManagedRun>>>,
    persistence: &RwLock<Option<Arc<dyn ExecutionStore>>>,
    run_id: RunId,
    runtime_event: &agent_runtime::RunEvent,
) {
    if let RuntimeRunEventKind::ModelUsageRecorded { record } = &runtime_event.kind {
        if let Some(storage) = current_storage(persistence)
            && let Err(error) = storage.append_usage(record.clone()).await
        {
            error!(run_id = %run_id, invocation_id = %record.invocation_id, %error, "failed to persist model usage record");
        }
        return;
    }
    let event = {
        let mut runs = runs.lock().await;
        let Some(entry) = runs.get_mut(&run_id) else {
            return;
        };
        entry.record_runtime(runtime_event);
        entry.events.last().cloned()
    };
    if let (Some(storage), Some(event)) = (current_storage(persistence), event)
        && let Err(error) = storage.append_event(to_stored_event(run_id, &event)).await
    {
        error!(run_id = %run_id, sequence = event.sequence, %error, "failed to persist live runtime event");
    }
}

fn current_storage(
    slot: &RwLock<Option<Arc<dyn ExecutionStore>>>,
) -> Option<Arc<dyn ExecutionStore>> {
    slot.read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

fn queued_event() -> RunEvent {
    RunEvent {
        sequence: 0,
        kind: RunEventKind::Queued,
        iteration: None,
        tool_name: None,
        model_id: None,
        next_model_id: None,
        model_candidates: None,
        attempted_candidates: None,
        error_category: None,
        occurred_at: SystemTime::now(),
    }
}

async fn persist_snapshot_and_event(
    storage: &dyn ExecutionStore,
    run: &Run,
    event: &RunEvent,
) -> Result<(), agent_storage::StorageError> {
    storage.update_run(to_stored_run(run)).await?;
    storage.append_event(to_stored_event(run.id, event)).await
}

/// Finds any durable tool-start event for a run without a checkpoint.
async fn has_tool_execution_started(
    storage: &dyn ExecutionStore,
    run_id: Uuid,
) -> Result<bool, String> {
    storage
        .list_events(run_id, None)
        .await
        .map_err(|error| error.to_string())
        .map(|events| {
            events
                .iter()
                .any(|event| event.kind == "tool_execution_started")
        })
}

/// Finds tool starts that occurred after the checkpoint boundary. Without a
/// newer checkpoint, the external side effect may have happened even though
/// its result is absent from the durable transcript.
async fn tool_execution_after_checkpoint(
    storage: &dyn ExecutionStore,
    run_id: Uuid,
    checkpoint_created_at: DateTime<Utc>,
) -> Result<Option<StoredRunEvent>, String> {
    storage
        .list_events(run_id, None)
        .await
        .map_err(|error| error.to_string())
        .map(|events| {
            events.into_iter().find(|event| {
                event.kind == "tool_execution_started" && event.occurred_at > checkpoint_created_at
            })
        })
}

async fn recover_interrupted_run(
    storage: &dyn ExecutionStore,
    mut run: StoredRun,
) -> Result<StoredRun, agent_storage::StorageError> {
    if !matches!(
        run.status,
        StoredRunStatus::Queued | StoredRunStatus::Running
    ) {
        return Ok(run);
    }

    run.status = StoredRunStatus::Cancelled;
    run.finished_at = Some(Utc::now());
    run.error = Some("execution was interrupted by an application restart".into());
    storage.update_run(run.clone()).await?;

    let events = storage.list_events(run.id, None).await?;
    storage
        .append_event(StoredRunEvent {
            run_id: run.id,
            sequence: events.len() as u64,
            kind: "cancelled".into(),
            iteration: None,
            tool_name: None,
            model_id: None,
            next_model_id: None,
            model_candidates: None,
            attempted_candidates: None,
            error_category: None,
            occurred_at: Utc::now(),
        })
        .await?;
    Ok(run)
}

fn to_stored_run(run: &Run) -> StoredRun {
    StoredRun {
        id: run.id.as_uuid(),
        conversation_id: run.conversation_id,
        agent: run.agent.clone(),
        input: run.input.clone(),
        status: match run.status {
            RunStatus::Queued => StoredRunStatus::Queued,
            RunStatus::Running => StoredRunStatus::Running,
            RunStatus::Completed => StoredRunStatus::Completed,
            RunStatus::Failed => StoredRunStatus::Failed,
            RunStatus::Cancelled => StoredRunStatus::Cancelled,
            RunStatus::TimedOut => StoredRunStatus::TimedOut,
            RunStatus::MaxIterationsReached => StoredRunStatus::MaxIterationsReached,
        },
        created_at: DateTime::<Utc>::from(run.created_at),
        started_at: run.started_at.map(DateTime::<Utc>::from),
        finished_at: run.finished_at.map(DateTime::<Utc>::from),
        response: run.response.clone(),
        error: run.error.clone(),
    }
}

fn from_stored_run(run: StoredRun) -> Run {
    Run {
        id: RunId::from_uuid(run.id),
        agent: run.agent,
        input: run.input,
        conversation_id: run.conversation_id,
        status: match run.status {
            StoredRunStatus::Queued => RunStatus::Queued,
            StoredRunStatus::Running => RunStatus::Running,
            StoredRunStatus::Completed => RunStatus::Completed,
            StoredRunStatus::Failed => RunStatus::Failed,
            StoredRunStatus::Cancelled => RunStatus::Cancelled,
            StoredRunStatus::TimedOut => RunStatus::TimedOut,
            StoredRunStatus::MaxIterationsReached => RunStatus::MaxIterationsReached,
        },
        created_at: run.created_at.into(),
        started_at: run.started_at.map(Into::into),
        finished_at: run.finished_at.map(Into::into),
        response: run.response,
        error: run.error,
    }
}

fn to_stored_event(run_id: RunId, event: &RunEvent) -> StoredRunEvent {
    StoredRunEvent {
        run_id: run_id.as_uuid(),
        sequence: event.sequence,
        kind: event_kind_name(event.kind).to_owned(),
        iteration: event.iteration,
        tool_name: event.tool_name.clone(),
        model_id: event.model_id.clone(),
        next_model_id: event.next_model_id.clone(),
        model_candidates: event.model_candidates.clone(),
        attempted_candidates: event.attempted_candidates,
        error_category: event.error_category.map(str::to_owned),
        occurred_at: DateTime::<Utc>::from(event.occurred_at),
    }
}

fn from_stored_event(event: StoredRunEvent) -> RunEvent {
    RunEvent {
        sequence: event.sequence,
        kind: parse_event_kind(&event.kind).unwrap_or(RunEventKind::Failed),
        iteration: event.iteration,
        tool_name: event.tool_name,
        model_id: event.model_id,
        next_model_id: event.next_model_id,
        model_candidates: event.model_candidates,
        attempted_candidates: event.attempted_candidates,
        error_category: event.error_category.as_deref().and_then(static_category),
        occurred_at: event.occurred_at.into(),
    }
}

fn static_category(value: &str) -> Option<&'static str> {
    Some(match value {
        "configuration" => "configuration",
        "authorization" => "authorization",
        "model" => "model",
        "tool" => "tool",
        "timeout" => "timeout",
        "cancellation" => "cancellation",
        "rate_limited" => "rate_limited",
        "quota_exceeded" => "quota_exceeded",
        "transient" => "transient",
        "candidate_unavailable" => "candidate_unavailable",
        "permanent" => "permanent",
        _ => return None,
    })
}

fn event_kind_name(kind: RunEventKind) -> &'static str {
    match kind {
        RunEventKind::Queued => "queued",
        RunEventKind::Started => "started",
        RunEventKind::Completed => "completed",
        RunEventKind::Failed => "failed",
        RunEventKind::Cancelled => "cancelled",
        RunEventKind::TimedOut => "timed_out",
        RunEventKind::MaxIterationsReached => "max_iterations_reached",
        RunEventKind::ModelRequested => "model_requested",
        RunEventKind::ModelCandidatesDiscovered => "model_candidates_discovered",
        RunEventKind::ModelCandidateAttemptStarted => "model_candidate_attempt_started",
        RunEventKind::ModelCandidateAttemptFailed => "model_candidate_attempt_failed",
        RunEventKind::ModelFallback => "model_fallback",
        RunEventKind::ModelSelected => "model_selected",
        RunEventKind::ModelRoutingFailed => "model_routing_failed",
        RunEventKind::ModelResponded => "model_responded",
        RunEventKind::ToolExecutionStarted => "tool_execution_started",
        RunEventKind::ToolExecutionFinished => "tool_execution_finished",
        RunEventKind::HallucinatedToolInvocation => "hallucinated_tool_invocation",
        RunEventKind::ModelFailed => "model_failed",
        RunEventKind::RuntimeCancelled => "runtime_cancelled",
        RunEventKind::RuntimeTimedOut => "runtime_timed_out",
    }
}

fn parse_event_kind(value: &str) -> Option<RunEventKind> {
    Some(match value {
        "queued" => RunEventKind::Queued,
        "started" => RunEventKind::Started,
        "completed" => RunEventKind::Completed,
        "failed" => RunEventKind::Failed,
        "cancelled" => RunEventKind::Cancelled,
        "timed_out" => RunEventKind::TimedOut,
        "max_iterations_reached" => RunEventKind::MaxIterationsReached,
        "model_requested" => RunEventKind::ModelRequested,
        "model_candidates_discovered" => RunEventKind::ModelCandidatesDiscovered,
        "model_candidate_attempt_started" => RunEventKind::ModelCandidateAttemptStarted,
        "model_candidate_attempt_failed" => RunEventKind::ModelCandidateAttemptFailed,
        "model_fallback" => RunEventKind::ModelFallback,
        "model_selected" => RunEventKind::ModelSelected,
        "model_routing_failed" => RunEventKind::ModelRoutingFailed,
        "model_responded" => RunEventKind::ModelResponded,
        "tool_execution_started" => RunEventKind::ToolExecutionStarted,
        "tool_execution_finished" => RunEventKind::ToolExecutionFinished,
        "hallucinated_tool_invocation" => RunEventKind::HallucinatedToolInvocation,
        "model_failed" => RunEventKind::ModelFailed,
        "runtime_cancelled" => RunEventKind::RuntimeCancelled,
        "runtime_timed_out" => RunEventKind::RuntimeTimedOut,
        _ => return None,
    })
}
