# Agent service

Orchestration and lifecycle management for concurrent agent runs.

## Run lifecycle

`RunManager` accepts run submissions and assigns stable run identifiers. A bounded Tokio queue decouples submission from execution, and a worker pool runs independent executions through the `RunExecutor` interface.

The service owns the lifecycle around an individual runtime execution:

- Track run status and lifecycle transitions.
- Publish ordered lifecycle and runtime events.
- Request cancellation and distinguish cancellation outcomes.
- Supervise execution and report successful, failed, cancelled or timed-out completion.
- Enforce configured queue and worker limits.
- Persist run snapshots, events, messages, usage and checkpoints when an `ExecutionStore` is configured.
- Inspect a durable checkpoint and enqueue a safe resume; the server uses this path during startup recovery.

The service does not implement the agent conversation loop or tool execution; those belong to `agent-runtime`. The `AgentRuntimeExecutor` adapter connects the service to the runtime, resolving the configured agent and its dependencies for each submitted run.

### Persistence and recovery

The server composes `RunManager` with `SqliteExecutionStore` and scans persisted queued/running runs before starting the task scheduler or accepting requests. It reconstructs `ToolContext` from one of three durable ownership sources: a live conversation owner, a task/run association plus the current task definition, or the authenticated EME user ID recorded for a direct API run. All three ownership paths use the same `agent-service::rebuild_tool_context` resolver for current user profiles, linked Telegram identities and family membership; `resolve_user_owner` also centralizes stable-user and legacy Telegram-owner resolution. Only the durable ownership lookup differs by source. Checkpoint context is never trusted. `RunManager::resume` then validates run identity and checkpoint/transcript consistency before execution.

Resume is deliberately conservative:

- A running run without a safe checkpoint requires intervention.
- A checkpoint containing unresolved tool calls requires intervention rather than blindly replaying a potentially completed external side effect.
- A persisted `tool_execution_started` event after the latest checkpoint—or any tool-start event when no checkpoint exists—also requires intervention: the external side effect may have happened without a durable result/checkpoint.
- A queued run without a checkpoint can be resumed only when its persisted input/transcript is consistent and no tool execution has started.

Automatic startup recovery supports Telegram-owned conversation runs, scheduled-task runs with a still-present task definition, and direct API runs submitted after durable principal ownership was introduced. Conversation-less task runs use the task's current owner and family selection; direct API runs restore the minimal user/Telegram context originally supplied by that endpoint. Runs with missing or ambiguous ownership, deleted task definitions, unavailable user profiles, or no-longer-authorized family selections are skipped. Legacy direct API runs without a persisted owner remain unrecoverable. A full queue also leaves remaining candidates for a later startup. This is conservative at-least-once orchestration, not exactly-once execution: tool starts after the latest checkpoint are never replayed automatically.

## Scheduled tasks

Scheduling is implemented by the separate `tasks-tool` crate, not by `agent-service`. The server loads task definitions from TOML files in `data/tasks/` and starts `TaskScheduler`, which submits due executions through `RunManager`.

Each file selects an existing agent, provides the prompt to execute, and defines either a recurring cron schedule or a one-time RFC3339 timestamp.

Recurring task example:

```toml
name = "daily-weather"
description = "Daily weather report"
agent = "secretario"
prompt = "Retrieve and summarize today's weather forecast for Salamanca."
schedule = "0 0 8 * * *"
timezone = "Europe/Madrid"
enabled = true
```

Cron expressions use six fields (seconds, minutes, hours, day of month, month, day of week). The optional timezone defaults to UTC. One-time tasks use `at = "2026-11-20T09:00:00+01:00"`; the timestamp must include its UTC offset and cannot be combined with `schedule` or `timezone`.

Tasks are validated at startup. Disabled tasks are not scheduled, and expired one-time tasks are ignored. Each due task is submitted through `RunManager`, so normal execution concurrency and queue limits still apply. A full queue is logged and the occurrence is skipped; missed recurring occurrences are not replayed after a restart. Task definitions are reloaded only when the server restarts.

## Boundaries

- `agent-service` owns run submission, worker coordination, cancellation, supervision, run lifecycle and runtime-event routing.
- `agent-runtime` executes one agent run, including model interaction, tool dispatch and authorization.
- `agent-storage` owns persistence contracts and storage backends.
- `tasks-tool` owns scheduled-task definitions, persistence and scheduling.
- `agent-server` composes the components, exposes transports and owns application startup.