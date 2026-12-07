use super::*;
use crate::RunId;
use agent_runtime::{
    CancellationToken, EventSink, Message, RunEvent as RuntimeEvent,
    RunEventKind as RuntimeEventKind, RuntimeCheckpoint, ToolContext,
};
use agent_storage::{
    CheckpointStore, ConversationMessageStore, ExecutionCheckpoint, RunEventStore, RunStore,
    SqliteConversationStore, SqliteExecutionStore, StoredRun, StoredRunEvent, StoredRunStatus,
};
use async_trait::async_trait;
use std::{sync::Arc, time::Duration};
use tokio::sync::Notify;
use uuid::Uuid;

struct TranscriptExecutor;

#[async_trait]
impl RunExecutor for TranscriptExecutor {
    async fn execute(
        &self,
        _run_id: RunId,
        _agent: String,
        input: String,
        mut history: Vec<Message>,
        _context: ToolContext,
        _cancellation: CancellationToken,
    ) -> Result<ExecutionReport, String> {
        history.push(Message::User { content: input });
        history.push(Message::Assistant {
            content: Some("persisted answer".into()),
            tool_calls: Vec::new(),
            model_id: Some("test/model".into()),
            generated_at: Some(chrono::Utc::now()),
        });
        Ok(ExecutionReport {
            outcome: ExecutionOutcome::Completed(Some("persisted answer".into())),
            runtime_events: Vec::new(),
            messages: Some(history),
            artifacts: Vec::new(),
        })
    }
}

#[tokio::test]
async fn run_and_conversation_transcript_survive_manager_restart() {
    let directory = std::env::temp_dir().join(format!("eme-run-resume-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    let database = directory.join("conversations.sqlite");
    let conversations = Arc::new(SqliteConversationStore::open(&database).unwrap());
    let conversation = conversations.create("owner", "assistant").unwrap();
    let execution = Arc::new(SqliteExecutionStore::open(&database).unwrap());

    let manager = RunManager::new(Arc::new(TranscriptExecutor), 1, 2)
        .unwrap()
        .with_storage(execution.clone());
    let run_id = manager
        .submit(
            "assistant",
            "current prompt",
            Vec::new(),
            ToolContext {
                conversation_id: Some(conversation.id.to_string()),
                ..ToolContext::default()
            },
        )
        .await
        .unwrap();

    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let run = manager.get(run_id).await.unwrap();
            let messages = execution
                .list_messages(Uuid::parse_str(&conversation.id.to_string()).unwrap())
                .await
                .unwrap();
            if run.status == crate::RunStatus::Completed && messages.len() == 2 {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("run and transcript should be persisted");

    let run = execution.get_run(run_id.as_uuid()).await.unwrap().unwrap();
    assert_eq!(run.status, agent_storage::StoredRunStatus::Completed);
    let events = execution.list_events(run_id.as_uuid(), None).await.unwrap();
    assert_eq!(
        events
            .iter()
            .map(|event| event.sequence)
            .collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
    assert_eq!(events[0].kind, "queued");
    assert_eq!(events[1].kind, "started");
    assert_eq!(events[2].kind, "completed");

    let conversation_id = Uuid::parse_str(&conversation.id.to_string()).unwrap();
    let stored_messages = execution.list_messages(conversation_id).await.unwrap();
    assert!(
        matches!(&stored_messages[0].message, Message::User { content } if content == "current prompt")
    );
    assert!(
        matches!(&stored_messages[1].message, Message::Assistant { content: Some(content), .. } if content == "persisted answer")
    );
    assert!(
        stored_messages
            .iter()
            .all(|message| message.run_id == Some(run_id.as_uuid()))
    );

    drop(manager);
    drop(execution);
    drop(conversations);
    let reopened = SqliteExecutionStore::open(&database).unwrap();
    assert_eq!(
        reopened
            .get_run(run_id.as_uuid())
            .await
            .unwrap()
            .unwrap()
            .status,
        agent_storage::StoredRunStatus::Completed
    );
    assert_eq!(
        reopened.list_messages(conversation_id).await.unwrap().len(),
        2
    );
    drop(reopened);
    let _ = std::fs::remove_dir_all(directory);
}

struct LiveEventExecutor {
    started: Arc<Notify>,
    release: Arc<Notify>,
}

#[async_trait]
impl RunExecutor for LiveEventExecutor {
    async fn execute(
        &self,
        _run_id: RunId,
        _agent: String,
        _input: String,
        _history: Vec<Message>,
        _context: ToolContext,
        _cancellation: CancellationToken,
    ) -> Result<ExecutionReport, String> {
        Err("the live event executor must receive an event sink".into())
    }

    async fn execute_with_event_sink(
        &self,
        run_id: RunId,
        _agent: String,
        input: String,
        mut history: Vec<Message>,
        _context: ToolContext,
        _cancellation: CancellationToken,
        event_sink: Arc<dyn EventSink>,
    ) -> Result<ExecutionReport, String> {
        event_sink.emit(&RuntimeEvent {
            run_id: run_id.as_uuid(),
            iteration: 1,
            kind: RuntimeEventKind::ToolExecutionStarted {
                tool_call_id: "tool-call-1".into(),
                name: "slow_tool".into(),
            },
        });
        self.started.notify_one();
        self.release.notified().await;

        history.push(Message::User { content: input });
        history.push(Message::Assistant {
            content: Some("done".into()),
            tool_calls: Vec::new(),
            model_id: Some("test/model".into()),
            generated_at: Some(chrono::Utc::now()),
        });
        Ok(ExecutionReport {
            outcome: ExecutionOutcome::Completed(Some("done".into())),
            runtime_events: Vec::new(),
            messages: Some(history),
            artifacts: Vec::new(),
        })
    }
}

#[tokio::test]
async fn runtime_events_are_durable_before_the_run_finishes() {
    let directory = std::env::temp_dir().join(format!("eme-live-events-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    let database = directory.join("conversations.sqlite");
    let conversations = Arc::new(SqliteConversationStore::open(&database).unwrap());
    let conversation = conversations.create("owner", "assistant").unwrap();
    let execution = Arc::new(SqliteExecutionStore::open(&database).unwrap());
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());

    let manager = RunManager::new(
        Arc::new(LiveEventExecutor {
            started: started.clone(),
            release: release.clone(),
        }),
        1,
        2,
    )
    .unwrap()
    .with_storage(execution.clone());
    let run_id = manager
        .submit(
            "assistant",
            "prompt",
            Vec::new(),
            ToolContext {
                conversation_id: Some(conversation.id.to_string()),
                ..ToolContext::default()
            },
        )
        .await
        .unwrap();

    tokio::time::timeout(Duration::from_secs(2), started.notified())
        .await
        .expect("executor should start");
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let events = execution.list_events(run_id.as_uuid(), None).await.unwrap();
            if events.len() >= 3 {
                assert_eq!(events[2].kind, "tool_execution_started");
                assert_eq!(events[2].tool_name.as_deref(), Some("slow_tool"));
                assert_eq!(
                    manager.get(run_id).await.unwrap().status,
                    crate::RunStatus::Running
                );
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("runtime event should be persisted while execution is blocked");

    release.notify_one();
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let completed = manager
                .get(run_id)
                .await
                .is_some_and(|run| run.status == crate::RunStatus::Completed);
            let events = execution.list_events(run_id.as_uuid(), None).await.unwrap();
            if completed && events.last().is_some_and(|event| event.kind == "completed") {
                assert_eq!(events.last().unwrap().sequence, 3);
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("run should complete after releasing the executor");

    drop(manager);
    drop(execution);
    drop(conversations);
    let _ = std::fs::remove_dir_all(directory);
}

#[tokio::test]
async fn scheduled_task_run_association_survives_manager_restart() {
    let directory = std::env::temp_dir().join(format!("eme-task-run-history-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    let database = directory.join("executions.sqlite");
    let execution = Arc::new(SqliteExecutionStore::open(&database).unwrap());
    let task_id = Uuid::new_v4();

    let manager = RunManager::new(Arc::new(TranscriptExecutor), 1, 2)
        .unwrap()
        .with_storage(execution.clone());
    let run_id = manager
        .submit_for_task(
            task_id,
            "assistant",
            "scheduled prompt",
            Vec::new(),
            ToolContext::default(),
        )
        .await
        .unwrap();

    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if manager
                .get(run_id)
                .await
                .is_some_and(|run| run.status == crate::RunStatus::Completed)
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("scheduled run should complete");

    let runs = manager.task_runs(task_id).await.unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].id, run_id);
    assert_eq!(runs[0].response.as_deref(), Some("persisted answer"));

    drop(manager);
    drop(execution);
    let reopened = Arc::new(SqliteExecutionStore::open(&database).unwrap());
    let manager = RunManager::new(Arc::new(TranscriptExecutor), 1, 2)
        .unwrap()
        .with_storage(reopened);
    let runs = manager.task_runs(task_id).await.unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].id, run_id);
    assert_eq!(runs[0].status, crate::RunStatus::Completed);

    drop(manager);
    let _ = std::fs::remove_dir_all(directory);
}

// Regression coverage for durable runs whose original worker disappeared at restart.
#[tokio::test]
async fn persisted_running_run_can_be_cancelled_after_manager_restart() {
    let directory = std::env::temp_dir().join(format!("eme-restart-cancel-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    let database = directory.join("conversations.sqlite");
    let conversations = SqliteConversationStore::open(&database).unwrap();
    let conversation = conversations.create("owner", "assistant").unwrap();
    let conversation_id = Uuid::parse_str(&conversation.id.to_string()).unwrap();
    let execution = Arc::new(SqliteExecutionStore::open(&database).unwrap());
    let run_id = Uuid::new_v4();
    let now = chrono::Utc::now();

    execution
        .insert_run(StoredRun {
            id: run_id,
            conversation_id: Some(conversation_id),
            agent: "assistant".into(),
            input: "interrupted prompt".into(),
            status: StoredRunStatus::Running,
            created_at: now,
            started_at: Some(now),
            finished_at: None,
            response: None,
            error: None,
        })
        .await
        .unwrap();
    for (sequence, kind) in [(0, "queued"), (1, "started")] {
        execution
            .append_event(StoredRunEvent {
                run_id,
                sequence,
                kind: kind.into(),
                iteration: None,
                tool_name: None,
                model_id: None,
                next_model_id: None,
                model_candidates: None,
                attempted_candidates: None,
                error_category: None,
                occurred_at: now,
            })
            .await
            .unwrap();
    }

    // This manager has no worker or cancellation token for the persisted run.
    let manager = RunManager::new(Arc::new(TranscriptExecutor), 1, 2)
        .unwrap()
        .with_storage(execution.clone());
    let id = RunId::from_uuid(run_id);
    assert_eq!(manager.cancel(id).await, Ok(CancelRunOutcome::Requested));
    assert_eq!(
        manager.get(id).await.unwrap().status,
        crate::RunStatus::Cancelled
    );
    assert_eq!(
        manager.cancel(id).await,
        Ok(CancelRunOutcome::AlreadyFinished)
    );
    let events = execution.list_events(run_id, None).await.unwrap();
    assert_eq!(events.last().unwrap().kind, "cancelled");

    drop(manager);
    drop(execution);
    drop(conversations);
    let _ = std::fs::remove_dir_all(directory);
}

#[tokio::test]
async fn deleting_conversation_waits_for_running_execution_cancellation() {
    let directory = std::env::temp_dir().join(format!("eme-delete-cancel-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    let database = directory.join("conversations.sqlite");
    let conversations = Arc::new(SqliteConversationStore::open(&database).unwrap());
    let conversation = conversations.create("owner", "assistant").unwrap();
    let execution = Arc::new(SqliteExecutionStore::open(&database).unwrap());

    struct WaitForCancellation;
    #[async_trait]
    impl RunExecutor for WaitForCancellation {
        async fn execute(
            &self,
            _run_id: RunId,
            _agent: String,
            _input: String,
            _history: Vec<Message>,
            _context: ToolContext,
            _cancellation: CancellationToken,
        ) -> Result<ExecutionReport, String> {
            // Deliberately ignore the token: the manager must still stop this
            // future rather than depending on executor cooperation.
            std::future::pending::<Result<ExecutionReport, String>>().await
        }
    }

    let manager = RunManager::new(Arc::new(WaitForCancellation), 1, 2)
        .unwrap()
        .with_storage(execution.clone());
    let run_id = manager
        .submit(
            "assistant",
            "running prompt",
            Vec::new(),
            ToolContext {
                conversation_id: Some(conversation.id.to_string()),
                ..ToolContext::default()
            },
        )
        .await
        .unwrap();

    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if manager
                .get(run_id)
                .await
                .is_some_and(|run| run.status == crate::RunStatus::Running)
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("run should start");

    let conversation_uuid = Uuid::parse_str(&conversation.id.to_string()).unwrap();
    manager
        .cancel_conversation(conversation_uuid)
        .await
        .unwrap();
    assert_eq!(
        manager.get(run_id).await.unwrap().status,
        crate::RunStatus::Cancelled
    );
    conversations.delete("owner", conversation.id).unwrap();
    assert!(conversations.get(conversation.id).is_err());

    drop(manager);
    drop(execution);
    drop(conversations);
    let _ = std::fs::remove_dir_all(directory);
}

#[tokio::test]
async fn coordinator_exposes_resumable_checkpoint_without_replaying_tools() {
    let directory = std::env::temp_dir().join(format!("eme-recovery-ready-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    let database = directory.join("executions.sqlite");
    let storage = Arc::new(SqliteExecutionStore::open(&database).unwrap());
    let run_id = Uuid::new_v4();
    let now = chrono::Utc::now();
    storage
        .insert_run(StoredRun {
            id: run_id,
            conversation_id: None,
            agent: "assistant".into(),
            input: "continue".into(),
            status: StoredRunStatus::Running,
            created_at: now,
            started_at: Some(now),
            finished_at: None,
            response: None,
            error: None,
        })
        .await
        .unwrap();
    storage
        .save_checkpoint(ExecutionCheckpoint {
            run_id,
            revision: 4,
            schema_version: 1,
            boundary: "after_tool_result".into(),
            payload: serde_json::json!({
                "iteration": 2,
                "messages": [
                    {"User": {"content": "continue"}},
                    {"Assistant": {
                        "content": null,
                        "tool_calls": [{
                            "id": "call-1",
                            "name": "calendar.create_event",
                            "arguments": {},
                            "provider_metadata": null
                        }],
                        "model_id": null,
                        "generated_at": null
                    }},
                    {"Tool": {
                        "tool_call_id": "call-1",
                        "name": "calendar.create_event",
                        "content": "created",
                        "is_error": false,
                        "provider_metadata": null
                    }}
                ]
            }),
            created_at: now,
        })
        .await
        .unwrap();

    let manager = RunManager::new(Arc::new(TranscriptExecutor), 1, 2)
        .unwrap()
        .with_storage(storage.clone());
    let decision = manager
        .inspect_recovery(RunId::from_uuid(run_id))
        .await
        .unwrap();
    assert!(matches!(
        decision,
        Some(agent_runtime::CheckpointRecovery::Resume(recovered))
            if recovered.run_id == run_id && recovered.checkpoint_revision == 4
    ));

    drop(manager);
    drop(storage);
    let _ = std::fs::remove_dir_all(directory);
}

#[tokio::test]
async fn coordinator_resumes_a_durable_checkpoint_through_the_worker() {
    struct ResumeOnlyExecutor;

    #[async_trait]
    impl RunExecutor for ResumeOnlyExecutor {
        async fn execute(
            &self,
            _run_id: RunId,
            _agent: String,
            _input: String,
            _history: Vec<Message>,
            _context: ToolContext,
            _cancellation: CancellationToken,
        ) -> Result<ExecutionReport, String> {
            Err("recovery must not restart the original input".into())
        }

        async fn resume(
            &self,
            checkpoint: RuntimeCheckpoint,
            _agent: String,
            context: ToolContext,
            _cancellation: CancellationToken,
            _event_sink: Arc<dyn EventSink>,
        ) -> Result<ExecutionReport, String> {
            assert_eq!(context.run_id, Some(checkpoint.run_id));
            let agent_runtime::CheckpointRecovery::Resume(recovered) =
                agent_runtime::inspect_checkpoint(&checkpoint)
                    .map_err(|error| error.to_string())?
            else {
                return Err("checkpoint unexpectedly requires intervention".into());
            };
            let mut messages = recovered.messages;
            messages.push(Message::Assistant {
                content: Some("resumed answer".into()),
                tool_calls: Vec::new(),
                model_id: Some("test/model".into()),
                generated_at: Some(chrono::Utc::now()),
            });
            Ok(ExecutionReport {
                outcome: ExecutionOutcome::Completed(Some("resumed answer".into())),
                runtime_events: Vec::new(),
                messages: Some(messages),
                artifacts: Vec::new(),
            })
        }
    }

    let directory = std::env::temp_dir().join(format!("eme-checkpoint-resume-{} ", Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    let database = directory.join("executions.sqlite");
    let storage = Arc::new(SqliteExecutionStore::open(&database).unwrap());
    let run_id = Uuid::new_v4();
    let now = chrono::Utc::now();
    storage
        .insert_run(StoredRun {
            id: run_id,
            conversation_id: None,
            agent: "assistant".into(),
            input: "continue".into(),
            status: StoredRunStatus::Running,
            created_at: now,
            started_at: Some(now),
            finished_at: None,
            response: None,
            error: None,
        })
        .await
        .unwrap();
    for (sequence, kind) in [(0, "queued"), (1, "started")] {
        storage
            .append_event(StoredRunEvent {
                run_id,
                sequence,
                kind: kind.into(),
                iteration: None,
                tool_name: None,
                model_id: None,
                next_model_id: None,
                model_candidates: None,
                attempted_candidates: None,
                error_category: None,
                occurred_at: now,
            })
            .await
            .unwrap();
    }
    storage
        .save_checkpoint(ExecutionCheckpoint {
            run_id,
            revision: 3,
            schema_version: 1,
            boundary: "after_tool_result".into(),
            payload: serde_json::json!({
                "iteration": 1,
                "messages": [
                    {"User": {"content": "continue"}},
                    {"Assistant": {
                        "content": null,
                        "tool_calls": [{
                            "id": "call-1",
                            "name": "calendar.create_event",
                            "arguments": {},
                            "provider_metadata": null
                        }],
                        "model_id": null,
                        "generated_at": null
                    }},
                    {"Tool": {
                        "tool_call_id": "call-1",
                        "name": "calendar.create_event",
                        "content": "created",
                        "is_error": false,
                        "provider_metadata": null
                    }}
                ]
            }),
            created_at: now,
        })
        .await
        .unwrap();

    let manager = RunManager::new(Arc::new(ResumeOnlyExecutor), 1, 2)
        .unwrap()
        .with_storage(storage.clone());
    let id = RunId::from_uuid(run_id);
    assert_eq!(manager.list().await[0].status, crate::RunStatus::Running);
    manager.resume(id, ToolContext::default()).await.unwrap();

    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if manager
                .get(id)
                .await
                .is_some_and(|run| run.status == crate::RunStatus::Completed)
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("resumed run should complete");

    let run = manager.get(id).await.unwrap();
    assert_eq!(run.response.as_deref(), Some("resumed answer"));
    let events = storage.list_events(run_id, None).await.unwrap();
    assert_eq!(
        events
            .iter()
            .map(|event| event.sequence)
            .collect::<Vec<_>>(),
        vec![0, 1, 2, 3]
    );
    assert_eq!(events[2].kind, "started");
    assert_eq!(events[3].kind, "completed");

    drop(manager);
    drop(storage);
    let _ = std::fs::remove_dir_all(directory);
}

#[tokio::test]
async fn coordinator_surfaces_unresolved_tool_calls_for_intervention() {
    let directory =
        std::env::temp_dir().join(format!("eme-recovery-intervention-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    let database = directory.join("executions.sqlite");
    let storage = Arc::new(SqliteExecutionStore::open(&database).unwrap());
    let run_id = Uuid::new_v4();
    let now = chrono::Utc::now();
    storage
        .insert_run(StoredRun {
            id: run_id,
            conversation_id: None,
            agent: "assistant".into(),
            input: "send an email".into(),
            status: StoredRunStatus::Running,
            created_at: now,
            started_at: Some(now),
            finished_at: None,
            response: None,
            error: None,
        })
        .await
        .unwrap();
    storage
        .save_checkpoint(ExecutionCheckpoint {
            run_id,
            revision: 2,
            schema_version: 1,
            boundary: "after_tool_result".into(),
            payload: serde_json::json!({
                "iteration": 1,
                "messages": [{
                    "Assistant": {
                        "content": null,
                        "tool_calls": [{
                            "id": "call-ambiguous",
                            "name": "email.send",
                            "arguments": {},
                            "provider_metadata": null
                        }],
                        "model_id": null,
                        "generated_at": null
                    }
                }]
            }),
            created_at: now,
        })
        .await
        .unwrap();

    let manager = RunManager::new(Arc::new(TranscriptExecutor), 1, 2)
        .unwrap()
        .with_storage(storage.clone());
    let decision = manager
        .inspect_recovery(RunId::from_uuid(run_id))
        .await
        .unwrap();
    assert!(matches!(
        decision,
        Some(agent_runtime::CheckpointRecovery::RequiresIntervention {
            run_id: recovered_run_id,
            checkpoint_revision: 2,
            pending_tool_calls
        }) if recovered_run_id == run_id
            && pending_tool_calls.len() == 1
            && pending_tool_calls[0].name == "email.send"
    ));
    assert!(
        manager
            .resume(RunId::from_uuid(run_id), ToolContext::default())
            .await
            .unwrap_err()
            .contains("requires intervention")
    );
    assert_eq!(
        manager.get(RunId::from_uuid(run_id)).await.unwrap().status,
        crate::RunStatus::Running
    );

    drop(manager);
    drop(storage);
    let _ = std::fs::remove_dir_all(directory);
}

#[tokio::test]
async fn recovery_requires_intervention_when_a_tool_started_after_the_checkpoint() {
    let directory = std::env::temp_dir().join(format!(
        "eme-recovery-tool-after-checkpoint-{}",
        Uuid::new_v4()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let database = directory.join("executions.sqlite");
    let storage = Arc::new(SqliteExecutionStore::open(&database).unwrap());
    let run_id = Uuid::new_v4();
    let checkpoint_time = chrono::Utc::now();
    let tool_started_at = checkpoint_time.clone() + chrono::Duration::seconds(1);

    storage
        .insert_run(StoredRun {
            id: run_id,
            conversation_id: None,
            agent: "assistant".into(),
            input: "create an event".into(),
            status: StoredRunStatus::Running,
            created_at: checkpoint_time.clone(),
            started_at: Some(checkpoint_time.clone()),
            finished_at: None,
            response: None,
            error: None,
        })
        .await
        .unwrap();
    for (sequence, kind, occurred_at) in [
        (0, "queued", checkpoint_time.clone()),
        (1, "started", checkpoint_time.clone()),
    ] {
        storage
            .append_event(StoredRunEvent {
                run_id,
                sequence,
                kind: kind.into(),
                iteration: None,
                tool_name: None,
                model_id: None,
                next_model_id: None,
                model_candidates: None,
                attempted_candidates: None,
                error_category: None,
                occurred_at,
            })
            .await
            .unwrap();
    }
    storage
        .save_checkpoint(ExecutionCheckpoint {
            run_id,
            revision: 1,
            schema_version: 1,
            boundary: "after_tool_result".into(),
            payload: serde_json::json!({
                "iteration": 1,
                "messages": [{"User": {"content": "create an event"}}]
            }),
            created_at: checkpoint_time.clone(),
        })
        .await
        .unwrap();
    storage
        .append_event(StoredRunEvent {
            run_id,
            sequence: 2,
            kind: "tool_execution_started".into(),
            iteration: Some(2),
            tool_name: Some("calendar.create_event".into()),
            model_id: None,
            next_model_id: None,
            model_candidates: None,
            attempted_candidates: None,
            error_category: None,
            occurred_at: tool_started_at,
        })
        .await
        .unwrap();

    let manager = RunManager::new(Arc::new(TranscriptExecutor), 1, 2)
        .unwrap()
        .with_storage(storage.clone());
    let id = RunId::from_uuid(run_id);
    let decision = manager.inspect_recovery(id).await.unwrap().unwrap();
    assert!(matches!(
        decision,
        agent_runtime::CheckpointRecovery::RequiresIntervention {
            run_id: recovered_run_id,
            checkpoint_revision: 1,
            ref pending_tool_calls,
        } if recovered_run_id == run_id
            && pending_tool_calls.len() == 1
            && pending_tool_calls[0].name == "calendar.create_event"
    ));
    assert!(
        manager
            .resume(id, ToolContext::default())
            .await
            .unwrap_err()
            .contains("tool execution started after the latest checkpoint")
    );

    drop(manager);
    drop(storage);
    let _ = std::fs::remove_dir_all(directory);
}

#[tokio::test]
async fn queued_recovery_requires_intervention_when_tool_execution_has_started_without_a_checkpoint()
{
    let directory = std::env::temp_dir().join(format!(
        "eme-recovery-no-checkpoint-{}",
        Uuid::new_v4()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let database = directory.join("executions.sqlite");
    let storage = Arc::new(SqliteExecutionStore::open(&database).unwrap());
    let run_id = Uuid::new_v4();
    let now = chrono::Utc::now();

    storage
        .insert_run(StoredRun {
            id: run_id,
            conversation_id: None,
            agent: "assistant".into(),
            input: "send a message".into(),
            status: StoredRunStatus::Queued,
            created_at: now,
            started_at: Some(now),
            finished_at: None,
            response: None,
            error: None,
        })
        .await
        .unwrap();
    for (sequence, kind) in [(0, "queued"), (1, "started"), (2, "tool_execution_started")] {
        storage
            .append_event(StoredRunEvent {
                run_id,
                sequence,
                kind: kind.into(),
                iteration: None,
                tool_name: (kind == "tool_execution_started").then(|| "message.send".into()),
                model_id: None,
                next_model_id: None,
                model_candidates: None,
                attempted_candidates: None,
                error_category: None,
                occurred_at: now,
            })
            .await
            .unwrap();
    }

    let manager = RunManager::new(Arc::new(TranscriptExecutor), 1, 2)
        .unwrap()
        .with_storage(storage.clone());
    let error = manager
        .resume(RunId::from_uuid(run_id), ToolContext::default())
        .await
        .unwrap_err();
    assert!(error.contains("no safe checkpoint exists"));
    assert_eq!(
        manager.get(RunId::from_uuid(run_id)).await.unwrap().status,
        crate::RunStatus::Queued
    );

    drop(manager);
    drop(storage);
    let _ = std::fs::remove_dir_all(directory);
}
