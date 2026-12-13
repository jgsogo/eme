# agent-runtime

## Purpose

The `agent-runtime` crate provides the execution engine for an individual agent run. It coordinates model interaction, conversation state, tool dispatch, authorization, and execution limits to carry a task through a multi-turn agent workflow.

It remains the core execution component used by higher-level services, without depending on an HTTP transport or a concrete persistence backend.

## Responsibilities

The crate implements:

- **Agent definition and configuration:** the data structures and loading mechanisms that describe an agent's instructions, required model capabilities, available tools, and execution limits.
- **Model adaptation:** the boundary that adapts the provider-independent client interface from `agent-models` to the runtime's model request and response types.
- **Conversation loop:** the multi-turn execution process that sends conversation context to a model, interprets its response, dispatches requested tools, appends tool results, and continues until a terminal condition is reached.
- **Tool contracts and dispatch:** interfaces for executable tools and dispatchers, together with registration and lookup of tool implementations. Tool integrations load metadata and bind implementations through `ToolRegistry::register_from_file`; direct registration remains available for programmatically constructed definitions.
- **Tool definitions and validation:** loading tool metadata and validating model-provided arguments against declared JSON Schemas before execution.
- **Deterministic authorization:** policy interfaces and implementations that decide whether a requested tool action is permitted independently of model output.
- **Concurrent invocation batches:** tool calls returned in the same model turn are dispatched concurrently, with at most eight active invocations per agent run. Each invocation retains the normal authorization, schema-validation, timeout, cancellation-context, and event-dispatch path. Results are correlated by tool-call ID and appended to the conversation in the model's original call order, regardless of completion order.
- **Execution lifecycle controls:** run identity, iteration limits, timeout and cancellation handling, and explicit terminal outcomes.
- **Execution events and failures:** structured events for candidate discovery, candidate attempts, fallback decisions, selected models, tool execution, cancellation, and timeouts. Routing events expose provider-qualified model IDs and failure categories without retaining provider response payloads.
- **Checkpoint support:** versioned runtime checkpoints at safe execution boundaries, with recovery inspection and resume support. A batch checkpoint is written only after all invocations requested in that model turn have settled and all corresponding results have been incorporated into the transcript. Recovery refuses checkpoints with unresolved tool calls that require human intervention.
- **Trusted runtime context:** inject the current UTC date and timestamp into every model request, independently of agent instructions and tool availability.
- **Typed artifacts:** expose an optional, scoped artifact capability to tools. Artifact references identify immutable structured values; the runtime derives access from authenticated user, conversation, and run context.

## Invocation semantics

The runtime treats every model-requested capability uniformly through the `Tool`/`ToolDispatcher` contract. A regular integration tool and the built-in `delegate_agent` capability are both tool invocations; delegation is not a separate orchestration path.

When a model returns multiple tool calls in one turn, the runtime fans them out through a bounded concurrent executor and fans their results back into the conversation. The runtime preserves the model's call order in the transcript even when invocations finish out of order. An invocation failure is returned as that invocation's tool error and does not prevent sibling invocations from completing. Run-level cancellation or timeout still terminates the run.

The concurrency limit is currently a runtime constant (eight active invocations per run), not an agent- or deployment-level configuration setting. The limit applies within one run; service-level worker limits continue to govern the number of independent runs.

A checkpoint is written at the batch boundary, after every invocation in the batch has settled. This avoids persisting a partial assistant tool-call batch as though it were a resumable conversation state. As with any external tool execution, cancellation or process failure cannot roll back side effects that have already occurred.

## Boundaries

- `agent-runtime` executes one agent run at a time from the caller's perspective; managing many concurrent runs, queueing, and worker coordination belong to `agent-service`.
- `agent-models` owns provider-specific model integrations; the runtime consumes its provider-independent interface.
- Tool implementations live in dedicated tool crates and are supplied to the runtime through its tool interfaces. Artifact-aware tools use the scoped capability in `ToolContext`; they never receive unrestricted store access.
- `agent-storage` owns durable persistence; the runtime does not depend on a particular database. Artifact persistence is supplied through the scoped capability by the host; the current server composes a SQLite-backed artifact store. The runtime remains independent of that backend.
- `agent-server` owns external transport and application startup.

## Current limitations

- The runtime's evaluation check is a narrow deterministic heuristic for detecting unsupported claims that a tool was used; it is not a general agent/model evaluation framework.
- The runtime does not provide a general human-approval workflow, tool sandbox, or resource-level capability policy engine.

## Non-goals

This crate will not provide a long-running multi-run service, an HTTP API, a distributed scheduler, a concrete database backend, or provider-specific networking code.
