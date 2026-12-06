# Inter-agent artifact exchange

## Status

Design proposal. This document describes a safe first increment for passing artifact-backed results between agents. It does not change runtime or storage behavior.

## Motivation

Artifacts let a run produce a typed, immutable result that can be referenced without copying its payload into the conversation transcript. Agent collaboration needs a controlled hand-off: a receiving agent must be able to resolve a result produced in another execution context without broadening the existing access rules.

A reference is an identifier, not a permission. Making artifact IDs globally resolvable, or treating possession of a reference as authorization, would undermine the current security model.

A hand-off must also outlive the receiving agent run. Consider a subagent that performs web search and returns a `web.search_results` artifact. The parent agent may need to inspect those results, reason over them, ask follow-up questions, invoke other agents/tools, and discuss selected sources with the user across several turns. Restricting access to the parent run that first received the result would make the hand-off too short-lived for this interaction.

## Proposed first increment

Support explicit hand-off between agents operating for the **same authenticated principal**, with delegated access bound to the **parent conversation**, not to an individual receiving run.

A trusted host/orchestrator creates a delegation grant for a specific artifact and a specific recipient conversation. Every run in that conversation may resolve the artifact while the grant remains valid. This makes the artifact available throughout the conversation lifecycle, including later turns and follow-up runs, while keeping access scoped and revocable.

The grant is not created by model input and is not inferred from a reference appearing in a prompt.

The grant should be narrow:

- one source artifact reference (including its type, schema version, and revision);
- one recipient conversation, identified by the host;
- the authenticated principal that owns that conversation;
- read-only access;
- an optional expiry no later than the source artifact's own expiry;
- an auditable issuer and creation time;
- revocation state.

The recipient may resolve the artifact only while the grant is valid and the authenticated principal and recipient conversation match. The normal owner, reference-integrity, expiry, and validation checks remain in force. A grant must not permit writes or mutation of the source artifact.

The grant should normally remain valid for the lifetime of the recipient conversation, subject to the source artifact's own expiry and explicit revocation. Deleting the recipient conversation must revoke/delete grants targeting it. Deleting the source artifact or its owning scope must make the grant unusable; a grant must not keep source data alive.

## Trust boundaries

- The authenticated principal is resolved by the host from its identity store.
- The source artifact is selected and checked by trusted orchestration code.
- The recipient conversation ID is generated/validated by the host, never accepted as an authority-bearing model parameter.
- Models may receive a compact reference/descriptor, but cannot create, widen, or revoke grants.
- The store must verify the grant on every resolution; caching a successful resolution must not turn a grant into permanent access.
- Every run resolving the delegated artifact must present trusted context for the same recipient conversation and principal.
- Grant lookup must not disclose whether an inaccessible artifact exists.

## Scope deliberately excluded from the first increment

- Cross-user or cross-principal sharing.
- Public, link-based, or bearer-token access.
- Workspace/family-wide visibility.
- Arbitrary artifact search across all conversations.
- Write access or mutation through a delegated reference.
- Automatic sharing based solely on common agent names or matching artifact types.

Cross-principal sharing would require a separate product-level consent and identity model. It should not be smuggled into this mechanism.

## Candidate workflow

1. A subagent creates and validates an immutable artifact in its normal run or conversation scope.
2. Trusted orchestration decides that the parent conversation needs the result.
3. The host verifies that the source and parent conversation belong to the same authenticated principal and creates a grant bound to the parent conversation.
4. The parent receives a descriptor and reference as part of the explicit hand-off. The descriptor can be included in the conversation's working context without copying the artifact payload into the transcript.
5. The parent can resolve the reference in any subsequent run belonging to that conversation. The store checks the principal, recipient conversation, grant, source artifact, and expiry on every resolution.
6. The grant remains usable across turns until the recipient conversation is deleted, the source artifact expires/is deleted, the grant expires, or the grant is revoked.

The exchange should pass references and bounded descriptors, not duplicate payloads into prompts. The payload is loaded only when the parent or another authorized consumer actually needs it. The parent should be able to select and inspect individual results in response to user questions rather than relying only on a one-time summary from the subagent.

## Storage and runtime implications to investigate

- Add a first-class delegation/grant model in `agent-artifacts`, separate from `ArtifactScope`. Sharing is an authorization relationship, not a new globally visible storage scope.
- Bind grants to an exact artifact identity/revision, principal, and recipient conversation.
- Extend the trusted access context or introduce a dedicated delegated-resolution capability. Avoid adding caller-controlled principal or conversation identifiers to ordinary `get` calls.
- Persist grants transactionally with enough information to verify the exact artifact and recipient conversation.
- Enforce the same behavior in the in-memory and SQLite implementations.
- Grants are reusable read access for the lifetime of the recipient conversation, not one-shot or run-lifetime capabilities. This supports follow-up turns, retries, and multiple parent-agent runs.
- Define behavior when the source conversation is deleted while a grant exists. The conservative default is that deleting the source artifact makes the grant unusable; a grant must not keep deleted data alive.
- Deleting the recipient conversation must remove/revoke all grants targeting it.
- Ensure expiry pruning and explicit deletion also remove or invalidate associated grants.
- Emit payload-safe audit events for grant creation, resolution, denial, expiry, and revocation.

## Implementation slices

1. **Domain contract:** grant type, validation rules, errors, and tests for exact artifact/principal/recipient-conversation binding.
2. **Storage:** in-memory and SQLite persistence, migration, transactional creation, expiry, revocation, and recipient-conversation cleanup.
3. **Runtime:** trusted delegated-resolution capability available to all runs in the authorized conversation, without exposing grant creation to model tools.
4. **Orchestration:** create grants only at an explicit subagent-to-parent hand-off boundary and make the descriptor/reference available to the parent conversation.
5. **End-to-end tests:** same-principal success across multiple parent runs/turns; wrong principal/conversation denial; altered revision denial; expired/revoked grant denial; source deletion invalidation; recipient conversation deletion cleanup; no payload exposure during discovery.

## Acceptance criteria

- A reference alone never grants access.
- A grant is bound to one exact artifact revision, authenticated principal, and recipient conversation.
- Any run in the authorized recipient conversation can resolve the artifact while the grant remains valid.
- A different principal or conversation cannot use the grant.
- Delegated access is read-only and rechecks expiry and source artifact existence.
- Deleting the recipient conversation revokes its grants; deleting the source artifact makes grants to it unusable.
- Both storage implementations enforce the same contract.
- No global or cross-principal artifact discovery is introduced.
- Multi-turn parent-agent use is covered by end-to-end authorization tests and documented in the artifact guide.

## Open design questions

- Should the grant be stored independently of the source conversation so long as the source artifact itself remains valid, or should source conversation deletion always invalidate it? The conservative proposal is to invalidate it.
- Is explicit revocation required through a host operation only, or do we also need a user-facing way to revoke a hand-off?
- Should delegation be represented as a separate grant table, or as an opaque capability record owned by the artifact store? In either case, the capability must not be a bearer secret exposed to the model.
