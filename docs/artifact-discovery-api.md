# Artifact discovery API

## Status

Implemented as a versioned, payload-free endpoint. The existing endpoint remains unchanged for compatibility.

## Endpoints

### Paginated discovery

`GET /v2/conversations/{conversation_id}/artifacts`

The authenticated owner of the conversation can enumerate artifact descriptors with keyset pagination.

Example:

```http
GET /v2/conversations/…/artifacts?limit=50&type=web.search_results&created_after=2026-12-01T00:00:00Z
```

Response:

```json
{
  "artifacts": [],
  "next_cursor": "opaque-base64url-token-or-null"
}
```

Query parameters:

| Parameter | Meaning | Validation |
| --- | --- | --- |
| `limit` | Maximum descriptors in this page | Default 50; minimum 1; maximum 100 |
| `cursor` | Continue after a prior page | Opaque URL-safe token, at most 2,048 characters, bound to owner, conversation, and normalized filters |
| `type` | Exact artifact type ID | Optional; trimmed; 1–128 bytes |
| `created_after` | Inclusive lower creation-time bound | Optional RFC 3339 timestamp |
| `created_before` | Exclusive upper creation-time bound | Optional RFC 3339 timestamp |

Malformed timestamps, invalid or mismatched cursors, invalid limits, and inverted time ranges return `400 Bad Request`.

### Legacy discovery

`GET /conversations/{conversation_id}/artifacts`

The existing endpoint keeps its JSON-array response and 100-descriptor cap. It is implemented using the same storage query with a maximum page size of 100. Existing clients therefore do not need to migrate immediately.

## Pagination semantics

- Uses keyset pagination with a deterministic descending order by `created_at`, then artifact ID as a unique tie-breaker.
- Fetches `limit + 1` rows to determine whether another page exists.
- Returns `next_cursor: null` when no further page exists.
- The cursor carries a version, a SHA-256 fingerprint of the authenticated principal, conversation ID, normalized filters, and the last row's ordering position. It does not expose the internal principal ID.
- The cursor is base64url-encoded, not a secret or an authorization capability. Every request still verifies conversation ownership and the storage layer checks the trusted access context.
- The cursor is not cryptographically signed. Clients must treat it as opaque; tampering can alter page position but cannot bypass conversation ownership or artifact authorization.
- A cursor cannot be reused with another principal, conversation, or filter set. Changing the page size between requests is allowed.
- The store normalizes persisted creation timestamps to fixed-precision UTC before ordering, so string-based SQLite keyset comparisons match the in-memory DateTime ordering.
- Keyset pagination avoids offset-shift duplicates; it does not promise a multi-request database snapshot. Newer inserts do not appear in later pages before the cursor, and artifacts that expire between requests are omitted.

## Scope and visibility

The store query remains scoped to the authenticated principal and explicit conversation scope. It returns:
- Artifacts created directly in that conversation.
- Artifacts explicitly delegated to that conversation by the trusted inter-agent hand-off path.

Delegated artifacts remain read-only and are included only while both the source artifact and its grant are valid. Discovery returns descriptors only; resolving a selected reference still goes through the normal authorization/expiry checks. A descriptor or cursor never grants payload access.

## Storage

The backend-independent `ArtifactPageQuery` and `ArtifactPage` types live in `agent-artifacts`. Both in-memory and SQLite stores implement the same contract, including type/time filters, expiry filtering, delegated descriptors, and stable keyset ordering.

SQLite adds an index over owner, scope, creation time, and artifact ID, plus an index for recipient-conversation grant lookup. Existing creation timestamps are normalized once during migration before the new index-backed order is used.

## Compatibility

The versioned endpoint avoids changing the legacy array response. No client migration is required for the initial rollout; a client can adopt v2 when it needs to enumerate more than 100 descriptors or use filters.
