# Artifacts: structured state beyond the conversation

## The problem

An AI agent does more than exchange messages with a language model. It searches, calculates, retrieves records, transforms data, calls external systems, and delegates work to other agents. These operations often produce structured results that are too large, too precise, or too important to treat as ordinary chat text.

A conversation transcript is a poor place to make those results the system's source of truth:

- **Context is a scarce resource.** Repeating large tool outputs in every model turn consumes tokens that could be used for reasoning and user-facing work.
- **Conversation history is not a data store.** Messages are optimized for communication, not typed retrieval, lifecycle management, access control, or structured queries.
- **Text can lose meaning.** Structured values flattened into prose or loosely formatted JSON can be truncated, paraphrased, or interpreted inconsistently by a model.
- **Models should not be authoritative for critical facts.** Dates, calculations, identifiers, permissions, and other exact values should be produced and checked by deterministic application code—not reconstructed from an earlier assistant message.
- **Agents need to collaborate.** A result created by one tool or run may be needed by another tool or a later run. Copying the entire result through the transcript is an awkward and fragile hand-off.

The platform therefore needs a way to retain structured results independently of the conversation, refer to them compactly, and resolve them under explicit runtime rules.

## The idea: artifacts and references

An **artifact** is a conversation-level representation of structured information that is useful to the user or to later steps in an agent workflow. It may contain a value in its own right, or it may refer to a resource owned by another domain subsystem. Examples include:

- A date resolved by a deterministic temporal tool and used by a later calendar operation.
- A reference to a persisted Note, whose canonical content remains in the Notes subsystem.
- A provider-confirmed Google Calendar event.
- A search result set, calculation, generated plan, report, or intermediate result passed between tools.

Artifacts are not synonymous with database entities. Some are transient workflow values; others represent persistent domain resources. Persistence is an explicit lifecycle choice, not a requirement for something to be an artifact.

An artifact has two complementary parts:

1. **The payload** is the actual structured value. It is intended for application and tool use, and need not be copied into the conversation.
2. **The metadata** describes the value: its type, schema version, revision, owner, scope, provenance, validation state, and creation time.

A tool or runtime operation can return an **artifact reference** instead of returning the full payload as conversational text. The reference is a compact, typed pointer to a particular artifact identity and revision. It carries enough information to detect mismatches, but it does not contain the artifact's data.

This creates a useful separation:

- The model can reason about the existence and purpose of a result.
- The runtime and tools can retrieve the exact structured value when an operation requires it.
- The application remains responsible for validating, interpreting, and presenting authoritative data.

### Artifacts and domain resources have different lifecycles

A domain resource is the canonical record owned by a subsystem such as Notes or Google Calendar. An artifact is the conversation-facing representation of that resource, or of a structured value produced during a workflow. The artifact may reference a domain resource; it must not silently become a second source of truth for it.

There are two useful lifecycle categories:

- **Resolved conversation values** preserve an exact interpretation that later turns may refer to. For example, `common.datetime.parse_datetime` creates a conversation-scoped `temporal.resolved_datetime` artifact when a conversation exists. A later run in that conversation can reuse the same instant, timezone and date instead of re-parsing a relative expression against a different current date. For one-shot executions without a conversation, the artifact is run-scoped and expires after 24 hours.
- **Persistent-resource artifacts** point to durable domain resources. For example, `notes.note` contains the ID of an existing Note and a small display projection such as its title. The Notes database remains authoritative for the note's content, ownership, sharing, and updates. The artifact does not duplicate the note body.

A provider-confirmed `google.calendar_event` is also a persistent-resource artifact: it records the event returned by Google Calendar and remains conversation-scoped so later turns can refer to it.

Do not create a second domain entity just to display something in the conversation. Conversely, do not persist every intermediate value indefinitely merely because it was useful enough to display once. Choose scope and expiry according to the resource's actual lifecycle.

A reference is not a capability or a secret. Knowing an artifact ID must never be sufficient to read its contents.

## The artifact store

The **artifact store** is the runtime boundary responsible for creating and resolving artifacts. It gives the platform one consistent contract while allowing the underlying storage implementation to evolve.

At a minimum, the store must:

- Create an artifact and return a payload-free descriptor/reference.
- Resolve a reference to its exact structured value.
- Check the caller's trusted identity and the artifact's scope on every read.
- Reject references whose type, schema version, or revision do not match the stored value.
- Preserve the metadata needed to understand where a value came from and what validation has been performed.

The store is deliberately separate from the conversation transcript. A conversation may contain a reference or a short description, while the full value remains in the store until a trusted tool or runtime component needs it.

### Scope and lifetime

Artifacts are not automatically visible everywhere. Their scope defines where they may be used:

- **Run-scoped artifacts** belong to one agent execution. They are useful for temporary intermediate results and cannot be resolved from a different run.
- **Conversation-scoped artifacts** belong to a conversation and can be reused by later runs in that same conversation, subject to the same principal's access checks.

This initial model does not imply global sharing across conversations. Broader sharing remains out of scope. Artifacts may carry an explicit expiry deadline; expired references are rejected, and trusted lifecycle code can prune expired rows or delete all artifacts in an exact owner/scope pair. No implicit retention period is imposed.

### Provenance and validation

Artifacts should be understandable and auditable, not just opaque blobs. Provenance records the operation that produced a value and can link it to parent artifacts used as inputs. Validation metadata distinguishes values that are unverified, validated, or invalid.

These fields do not make untrusted data safe by themselves. They provide structured information that trusted application code can use when deciding whether a value is suitable for a particular operation. In particular, artifact contents must not become trusted instructions or override authorization policy.

## Security model: references are not permissions

The model is not given direct access to the artifact store. It cannot choose an arbitrary principal, change a run identity, or grant itself access by inventing a reference.

Instead, the host runtime supplies a trusted access context, including the authenticated principal and the current conversation/run identity. The store checks that context whenever an artifact is resolved.

This is important because a reference may be visible in a transcript, passed between tools, or even supplied as untrusted input. It must remain only an identifier. Authorization comes from the runtime's trusted context and the store's checks—not from the model, the reference, or the fact that a caller knows an ID.

The intended flow is:

```text
Tool / runtime operation
        |
        | create structured result
        v
   Artifact store
        |
        | return compact descriptor/reference
        v
 Conversation / model context
        |
        | later, a trusted tool requests the value
        v
 Runtime supplies trusted access context
        |
        v
   Artifact store -- checks owner, scope and reference
        |
        | exact structured payload, if permitted
        v
 Trusted tool / application logic
```

## Why this matters for EME

Artifacts give EME a foundation for agents that work with real data and multi-step workflows, rather than agents that only exchange text.

They enable several important properties:

- **More useful context.** Keep prompts focused on the task instead of repeatedly embedding large intermediate payloads.
- **Exactness.** Let deterministic tools consume the original structured value rather than asking a model to reproduce it from prose.
- **Composability.** Allow tools and agent runs to pass results through explicit references instead of coupling themselves through transcript formatting.
- **Traceability.** Retain type, schema version, provenance, and validation information alongside the data.
- **Isolation.** Make access dependent on an authenticated principal and an explicit run or conversation scope.
- **Evolvability.** Keep the runtime independent of a particular database so storage can move from an in-memory implementation to a durable backend without changing the artifact concept.

This is a platform capability, not merely a prompt optimization. It gives EME a controlled way to manage the structured state that accumulates while agents work.

## Current implementation and planned evolution

The artifact domain model and storage contract live in the independent `agent-artifacts` crate. `agent-runtime` supplies the trusted scoped capability injected into tools, while `agent-storage` provides durable implementations:

- Artifact IDs are opaque; references include type, schema version, and revision.
- Artifacts are immutable. A changed value is represented by a new artifact, with provenance available to link it to earlier values.
- The initial scopes are run and conversation.
- The store checks principal ownership, scope, and reference consistency on every read.
- The store API is asynchronous and backend-independent.
- `InMemoryArtifactStore` provides a process-local implementation for deterministic tests and early integration.
- `agent-storage` provides `SqliteArtifactStore`, which stores payloads and descriptors separately and enforces the same owner/scope/reference checks on every read. The server opens `artifacts.sqlite` in its data directory and shares one store across configured agents and delegated runs. The adapter supports explicit expiry, expiry pruning, and owner/scope deletion; no automatic TTL is configured by default.

No implicit artifact TTL is configured; hosts must choose a retention policy. Artifacts created by a run remain available through the run-artifact API after a process restart for as long as their explicit expiry policy permits, even if a temporary conversation has been deleted.

- `InMemoryArtifactStore` remains useful for deterministic tests; the server uses SQLite so artifacts survive process restarts.
- The runtime includes authorized, bounded artifact descriptors in model context. `delegate_agent` can run only explicitly allowed child agents. After a successful child run, the trusted delegation tool grants the parent conversation read-only access to the validated artifacts returned by that run and includes their payload-free descriptors/references in its result. The child runs under the same authenticated principal but in an isolated execution context; it does not inherit the parent's conversation ID, transcript, or artifact capability. Grants are bound to the exact artifact identity/revision, principal, and recipient conversation, and are re-authorized on every resolution in that conversation, including later parent runs. They do not extend the source artifact's expiry or lifetime. Deleting the recipient conversation removes grants targeting it; deleting the source artifact or its owning scope, deleting the owner, or expiring the source artifact makes the grant unusable. The detailed implementation and its boundaries are described in the Inter-agent artifact exchange section below.
- Run artifact outputs are available independently of conversation transcript persistence. Conversation-scoped artifacts are reconstructed from successful tool messages in the authenticated transcript; artifacts created by the run are queried directly from SQLite using the authenticated owner and trusted provenance run ID, including conversation-scoped artifacts from temporary one-shot conversations. This also covers one-shot runs whose temporary conversation has been deleted and runs that stop, fail, time out, or reach the iteration limit. Only artifacts marked `Validated` are returned, and outputs are never added to model context.

- `temporal.resolved_datetime` has one strict schema contract (schema version 1). Existing SQLite payloads are migrated in place when the artifact store opens; artifact IDs, revisions, schema versions, descriptors, and references remain unchanged. The migration derives date, UTC offset, timezone abbreviation, and Unix timestamps from the stored instant and IANA timezone where available. Information that cannot be recovered is represented by the explicit `unknown` sentinel (including the original expression, resolution timestamp, interpretation kind, or timezone when absent). New producers must supply real metadata rather than using the sentinel when the value is known.

- All date/time tools return typed temporal artifact descriptors instead of raw structured JSON. Resolved instants use `temporal.resolved_datetime`; date differences, date metadata, and holiday results use `temporal.date_difference`, `temporal.date_info`, and `temporal.holidays`. With a conversation ID, artifacts are conversation-scoped and have no independent TTL: they remain available to later runs until conversation cleanup. In particular, this preserves the original interpretation of relative dates (for example, "next Friday") even when the user refers to them in a later turn. Without a conversation ID, artifacts fall back to run scope and expire after 24 hours.
- `notes.add` persists the Note through the existing Notes subsystem and also emits a conversation-scoped `notes.note` artifact. The artifact contains the Note ID and a bounded display projection; the Note record remains the source of truth and its body is not copied into the artifact.
- Every Google Calendar operation that accepts a time range requires `temporal.resolved_datetime` references; literal timestamp/date inputs are not accepted by event listing or availability checks.
- `google.list_events` stores each provider event as a `google.calendar_event` artifact and returns a `google.calendar_event_collection` artifact containing those references. `google.check_availability` returns a `google.calendar_availability` artifact containing only busy intervals.
- `google.create_event` requires start/end datetime artifact references. `google.update_event` requires a `google.calendar_event` reference to identify the event, and accepts a datetime artifact pair when changing its time. Provider-confirmed create/update results are returned only as `google.calendar_event` artifacts; raw event JSON is not duplicated in tool output.
- Artifact access and scope are checked before calendar operations. If the provider write succeeds but artifact persistence fails, the tool reports that the external write already succeeded and explicitly warns against blindly retrying it.
- Every `ToolRegistry` requires an `ArtifactStore`; the built-in `artifact.inspect` tool is therefore always registered. It rechecks trusted access and returns a bounded preview (4 KiB, depth 5 and 128 total nodes), never the full payload. `ToolContext` receives scoped artifact access only when the host supplies an authenticated principal; the store itself is never optional. The inspection response explicitly labels artifact content as data, not instructions or authorization. The default accepted serialized payload size is 1 MiB and can be overridden by trusted store configuration. Oversized values are rejected before insertion with a typed `PayloadTooLarge` error, so neither the in-memory nor SQLite backend stores a partial artifact.
- No implicit retention period is configured: producers or trusted host code must set `expires_at` when creating artifacts. The server periodically removes artifacts whose explicit expiry has passed. The storage adapter also exposes exact owner/scope deletion and owner-wide deletion. Conversation deletion invokes exact conversation-scope cleanup and reports failures for retry. The current server has no account-deletion workflow; when one is introduced, it must call `SqliteArtifactStore::delete_owner` with the persistent internal owner ID before the identity is discarded. This operation is idempotent and must never accept an owner ID from model input.
- Artifact lifecycle operations emit structured, payload-safe audit events for creation, resolution, denial, expiry and deletion.
- Conversation-scoped artifact descriptors can also be discovered through `GET /conversations/{conversation_id}/artifacts`. The endpoint verifies conversation ownership, derives the internal principal from the authenticated identity, and returns at most 100 non-expired descriptors without loading or exposing payloads. A discovered reference still requires a separate authorized inspection/resolution operation.
- Completed run outputs are available through an ownership-checked API. If the in-memory output cache is unavailable after restart, the server reconstructs references from the authenticated conversation transcript and re-resolves them against SQLite using the trusted owner and scope.
- The API returns deterministic renderings for validated artifacts. A tool may opt in for any artifact type by including a `_presentation` object in its payload with a short `title` and up to eight labelled dot-path `fields`. The renderer accepts only bounded scalar values (strings, numbers, booleans); it does not render nested objects or arrays. The built-in temporal and Google Calendar renderers remain as backwards-compatible fallbacks. The web console displays rendered facts in the separate `Artifacts` section and never rewrites model-generated assistant prose.

Durable storage is implemented behind the store contract in `agent-storage`; the runtime remains database-independent. Retention and deletion semantics are explicit and host-controlled, with conversation deletion cleanup and payload-safe lifecycle audit signals.

The design goal is to make structured data a first-class part of agent execution while keeping the model's role, the runtime's authority, and the storage lifecycle clearly separated. Resolved dates demonstrate reusable conversation context; Notes demonstrate artifacts that reference existing domain resources; Google Calendar demonstrates provider-confirmed persistent resources. All three use the same artifact contract without forcing them to share the same persistence semantics.


### Declaring authoritative presentation

Artifact producers can expose selected, deterministic facts without adding a server-side renderer for every new type. The optional `_presentation` payload member is a display hint interpreted only after the artifact has passed the trusted `Validated` check:

```json
{
  "title": "Research summary",
  "document_count": 3,
  "status": "complete",
  "_presentation": {
    "title": "Research summary",
    "fields": [
      { "label": "Status", "path": "status" },
      { "label": "Documents", "path": "document_count" }
    ]
  }
}
```

The API renderer resolves dot-separated object paths and renders only scalar strings, numbers, and booleans. It limits the title and labels, field count, and string length. Missing or unsupported values are omitted. An artifact must still be validated by trusted code; presentation metadata does not grant trust or authorization. The model cannot mark an artifact as validated merely by supplying this member.


### Expiry and cleanup operations

The server runs an expiry-pruning worker every hour by default. Change the interval with `--artifact-prune-interval-secs N`; set it to `0` to disable physical pruning. This does not change read-time expiry enforcement. An artifact with no `expires_at` remains until its scope or owner is deleted.

Conversation deletion already invokes exact conversation-scope cleanup. Account deletion is not currently exposed as a server operation; the account lifecycle must call `SqliteArtifactStore::delete_owner` using the stable internal user ID while that identity is still available. Keep this call in the same retryable deletion workflow as other owner data cleanup. Do not derive the owner ID from user-supplied or model-generated values.


## Inter-agent artifact exchange

### Status

Implemented.

The platform supports explicit, read-only artifact hand-off from a delegated child-agent run to the parent conversation. The implementation is shared by the in-memory and SQLite artifact stores and is wired into the built-in `delegate_agent` tool.

This section describes the current behaviour and its security boundaries. It is an implementation guide, not a proposal for future runtime or storage changes.

### Motivation

Artifacts let a run produce a typed, immutable result that can be referenced without copying its payload into the conversation transcript. Agent collaboration needs a controlled hand-off: a receiving agent must be able to resolve a result produced in another execution context without broadening the existing access rules.

A reference is an identifier, not a permission. Making artifact IDs globally resolvable, or treating possession of a reference as authorization, would undermine the artifact security model.

A hand-off must also outlive the receiving agent run. A parent may need to inspect a child result, reason over it, invoke other tools or agents, and discuss selected results with the user across several turns. Access is therefore bound to the parent conversation rather than the single run that first received the result.

### Implemented behaviour

The built-in `delegate_agent` tool performs the hand-off:

1. The parent agent requests delegation to a configured child agent.
2. The host checks the parent's trusted agent identity, the parent's `allowed_delegates` configuration, and the maximum delegation depth.
3. The child runs with its own agent definition and tool allow-list, under the same authenticated principal. It receives a new run ID and an isolated execution context; it does not inherit the parent's transcript, conversation ID, or artifact capability.
4. If the child run completes successfully, the runtime returns its validated artifact outputs to the trusted delegation tool.
5. When the parent has a conversation and trusted artifact access, the delegation tool grants that conversation read-only access to each returned child artifact.
6. The delegation result contains the child run metadata, the child's ordinary response, and payload-free artifact descriptors/references. It does not copy artifact payloads into the delegation result.
7. The parent can resolve or describe those references in later runs belonging to the same conversation. The runtime first attempts ordinary scope access and then uses delegated access when the artifact is outside the parent's own scope.

The grant is created by trusted host code at the delegation boundary. There is no model-facing grant operation, and a model cannot choose the authenticated principal or recipient conversation used for the grant.

If delegation runs without a parent conversation, no conversation grant is created. The child result still follows the normal run-output behaviour.

### Grant contract and authorization

A grant is a read-only authorization relationship, separate from `ArtifactScope`. It is bound to:

- the exact source artifact identity and revision (the reference's ID, type, schema version, and revision);
- the authenticated principal that owns the artifact and parent conversation;
- the recipient parent conversation, supplied by trusted runtime context;
- the source artifact's expiry, which the grant never extends.

The grant does not change the source artifact's owner or scope. It does not make the artifact globally visible, and it does not allow the recipient to create, update, or delete the source artifact.

Every delegated resolution checks the grant and the source artifact again. The store verifies the principal, recipient conversation, exact reference identity, source artifact existence, and expiry. Possession of an artifact reference alone is insufficient.

The runtime exposes delegated `get` and descriptor resolution through the scoped `ArtifactAccess` capability. The artifact store also supports explicit revocation for the current recipient conversation. Revocation is a trusted host operation, not a model-facing tool.

### Lifetime and cleanup

A grant remains usable across runs for the lifetime of its recipient conversation, subject to the source artifact's own lifetime and expiry. It does not keep source data alive.

The implemented lifecycle behaviour is:

- Deleting the recipient conversation removes grants addressed to that conversation.
- Deleting the source artifact or its owning scope removes grants associated with the source artifact.
- Deleting the owner removes that owner's artifacts and grants.
- Expiry pruning removes expired source artifacts and associated grants.
- An expired or deleted source artifact cannot be resolved through a remaining reference.

For run-scoped child outputs, the grant does not convert the source into a conversation-scoped artifact. It provides the parent conversation with a separate, read-only route to the original run-scoped artifact.

### Discovery

Authorized artifact discovery for a conversation includes artifacts granted to that conversation, alongside artifacts created directly in that conversation. Discovery returns payload-free descriptors only. Resolving a discovered reference still performs the normal authorization and expiry checks.

There is no arbitrary cross-conversation or global artifact search.

### Storage and runtime implementation

The backend-independent contract is defined by `ArtifactStore` in `agent-artifacts`:

- `grant` creates a grant for the current recipient conversation.
- `get_delegated` resolves the payload through a grant.
- `describe_delegated` resolves a payload-free descriptor through a grant.
- `revoke` removes the grant for the current conversation.

Both implementations enforce the same access model:

- `InMemoryArtifactStore` stores grants in process-local memory and is used for deterministic tests and lightweight execution.
- `SqliteArtifactStore` persists grants in `artifact_delegations`, introduced by migration `0016_artifact_delegations.sql`.

The runtime's `ArtifactAccess` capability supplies trusted identity and conversation context. The built-in `DelegateAgentTool` is the integration point that creates grants after a successful child run. The model receives descriptors and references, never the underlying store or grant authority.

### Security boundaries

The current mechanism intentionally supports only:

- the same authenticated principal on the parent and child execution;
- an explicitly configured parent-to-child delegation relationship;
- read-only access to exact artifact revisions;
- one host-selected recipient conversation per grant.

It does not support:

- cross-user or cross-principal sharing;
- public, link-based, or bearer-token access;
- workspace- or family-wide visibility;
- arbitrary artifact discovery across conversations;
- write access through a delegated reference;
- automatic sharing based only on agent names or matching artifact types.

Cross-principal sharing would require a separate product-level consent and identity model. It must not be inferred from this mechanism.

### Tests

The storage tests cover the grant contract across the two implementations:

- The in-memory store tests cover resolving and describing a child run-scoped artifact from a later parent run, isolation by recipient conversation and principal, and explicit revocation.
- The SQLite store tests cover resolving and describing a child run-scoped artifact from a later parent run, denial from another conversation, invalidation when the recipient conversation is deleted, and inclusion of delegated artifacts in authorized conversation discovery.

These are storage-level authorization and lifecycle tests. They do not replace end-to-end tests of the complete configured-agent workflow.
