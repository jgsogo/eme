# Inter-agent artifact exchange

## Status

Implemented.

The platform supports explicit, read-only artifact hand-off from a delegated child-agent run to the parent conversation. The implementation is shared by the in-memory and SQLite artifact stores and is wired into the built-in `delegate_agent` tool.

This document describes the current behaviour and its security boundaries. It is an implementation guide, not a proposal for future runtime or storage changes.

## Motivation

Artifacts let a run produce a typed, immutable result that can be referenced without copying its payload into the conversation transcript. Agent collaboration needs a controlled hand-off: a receiving agent must be able to resolve a result produced in another execution context without broadening the existing access rules.

A reference is an identifier, not a permission. Making artifact IDs globally resolvable, or treating possession of a reference as authorization, would undermine the artifact security model.

A hand-off must also outlive the receiving agent run. A parent may need to inspect a child result, reason over it, invoke other tools or agents, and discuss selected results with the user across several turns. Access is therefore bound to the parent conversation rather than the single run that first received the result.

## Implemented behaviour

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

## Grant contract and authorization

A grant is a read-only authorization relationship, separate from `ArtifactScope`. It is bound to:

- the exact source artifact identity and revision (the reference's ID, type, schema version, and revision);
- the authenticated principal that owns the artifact and parent conversation;
- the recipient parent conversation, supplied by trusted runtime context;
- the source artifact's expiry, which the grant never extends.

The grant does not change the source artifact's owner or scope. It does not make the artifact globally visible, and it does not allow the recipient to create, update, or delete the source artifact.

Every delegated resolution checks the grant and the source artifact again. The store verifies the principal, recipient conversation, exact reference identity, source artifact existence, and expiry. Possession of an artifact reference alone is insufficient.

The runtime exposes delegated `get` and descriptor resolution through the scoped `ArtifactAccess` capability. The artifact store also supports explicit revocation for the current recipient conversation. Revocation is a trusted host operation, not a model-facing tool.

## Lifetime and cleanup

A grant remains usable across runs for the lifetime of its recipient conversation, subject to the source artifact's own lifetime and expiry. It does not keep source data alive.

The implemented lifecycle behaviour is:

- Deleting the recipient conversation removes grants addressed to that conversation.
- Deleting the source artifact or its owning scope removes grants associated with the source artifact.
- Deleting the owner removes that owner's artifacts and grants.
- Expiry pruning removes expired source artifacts and associated grants.
- An expired or deleted source artifact cannot be resolved through a remaining reference.

For run-scoped child outputs, the grant does not convert the source into a conversation-scoped artifact. It provides the parent conversation with a separate, read-only route to the original run-scoped artifact.

## Discovery

Authorized artifact discovery for a conversation includes artifacts granted to that conversation, alongside artifacts created directly in that conversation. Discovery returns payload-free descriptors only. Resolving a discovered reference still performs the normal authorization and expiry checks.

There is no arbitrary cross-conversation or global artifact search.

## Storage and runtime implementation

The backend-independent contract is defined by `ArtifactStore` in `agent-artifacts`:

- `grant` creates a grant for the current recipient conversation.
- `get_delegated` resolves the payload through a grant.
- `describe_delegated` resolves a payload-free descriptor through a grant.
- `revoke` removes the grant for the current conversation.

Both implementations enforce the same access model:

- `InMemoryArtifactStore` stores grants in process-local memory and is used for deterministic tests and lightweight execution.
- `SqliteArtifactStore` persists grants in `artifact_delegations`, introduced by migration `0016_artifact_delegations.sql`.

The runtime's `ArtifactAccess` capability supplies trusted identity and conversation context. The built-in `DelegateAgentTool` is the integration point that creates grants after a successful child run. The model receives descriptors and references, never the underlying store or grant authority.

## Security boundaries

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

## Tests

The storage tests cover the grant contract across the two implementations:

- The in-memory store tests cover resolving and describing a child run-scoped artifact from a later parent run, isolation by recipient conversation and principal, and explicit revocation.
- The SQLite store tests cover resolving and describing a child run-scoped artifact from a later parent run, denial from another conversation, invalidation when the recipient conversation is deleted, and inclusion of delegated artifacts in authorized conversation discovery.

These are storage-level authorization and lifecycle tests. They do not replace end-to-end tests of the complete configured-agent workflow.

## Related documentation

- [Artifacts: structured state beyond the conversation](artifacts.md) describes the artifact model, storage contract, runtime access, lifecycle, and current integrations.
