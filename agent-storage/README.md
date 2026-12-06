# agent-storage

## Purpose

`agent-storage` provides persistence contracts and concrete storage backends for the EME platform. It keeps persistence models and database access separate from agent execution, service orchestration and HTTP transport.

## Execution history

The `ExecutionStore` contract combines storage interfaces for:

- Run records and lifecycle status.
- Ordered run events.
- Conversation messages associated with runs.
- Usage records and model pricing data.
- Scheduled-task run associations.
- Versioned execution checkpoints.

`SqliteExecutionStore` implements these contracts using SQLite. The server currently opens it against the configured conversation database path. The store applies the execution-history, usage, task-run, one-shot ownership, pagination and checkpoint migrations.

The service persists run snapshots and events as executions progress. Runtime checkpoints contain a schema version and a serialized execution payload. These primitives support explicit recovery inspection and safe resume, but they do not automatically restart work after a process crash and do not guarantee exactly-once external side effects.

## Other persistence

The crate also provides storage contracts and implementations for:

- Conversations and their ordered message history (`SqliteConversationStore`), including idempotent import of legacy conversation files.
- Artifacts (`SqliteArtifactStore`).
- Families and invitations (`SqliteFamilyStore`).
- External account connections and encrypted credentials.
- Connected calendars and model-catalog overrides.
- User identity storage, including file-backed and in-memory implementations.
- In-memory family, invitation and general storage implementations for tests and selected use cases.

Not every domain store shares the same database file or backend. The server composes each store explicitly.

## Boundaries

- `agent-storage` owns persistence contracts, stored data types and concrete storage adapters.
- `agent-service` decides when run state, messages, events, usage and checkpoints are persisted and when explicit resume is attempted.
- `agent-runtime` remains independent of database technology and interacts with checkpoint/artifact storage through capabilities.
- `agent-server` configures and composes the selected storage implementations.

## Non-goals

This crate does not schedule or execute agent runs, expose an HTTP API, or decide authorization policy. Persistence alone does not provide exactly-once semantics for external tool side effects; those require idempotency, reconciliation and authorization-aware recovery across service and tool boundaries.