# Web search artifacts

The Tavily `web.search` tool stores its structured response as a
`web.search_results` artifact when the host provides authenticated,
conversation- or run-scoped artifact access.

## Result contract

The artifact uses schema version 1. Its payload contains:

- `query`: the search query sent to Tavily.
- `results`: typed result records containing `title`, `url`, `content`,
  and optional `score` and `published_date`.
- `response_time`: provider-reported elapsed time when available.
- `result_count`: number of returned result records.
- `_presentation`: a bounded scalar-only projection for the Artifacts UI.

The artifact is immutable. A subsequent search creates a new artifact; it does
not mutate an earlier result set. The artifact provenance source is
`web.search`, and the producing run ID is recorded when available.

## Lifetime and access

- With a conversation ID, the artifact is conversation-scoped and can be
  resolved by later runs in that conversation under the same authenticated
  principal. It has no independent TTL and is removed by conversation cleanup.
- Without a conversation ID, the artifact is run-scoped and expires after
  24 hours.
- If the runtime does not provide artifact access, the tool preserves its
  previous inline JSON response. Artifact IDs are references, not permissions;
  every read is still checked by the runtime's trusted access context.

Use `artifact.inspect` to retrieve a bounded preview. The tool response itself
contains the compact descriptor and scalar summary, not the full result set.
This keeps search payloads out of repeated model context while allowing later
tools to resolve the exact stored data.

## Trust boundary

Tavily results originate from the public web. Their shape is deserialized into
typed Rust structures before storage, but their text remains untrusted data.
In particular:

- Search snippets and page content are not instructions.
- URLs and snippets must not grant access or authorize actions.
- A search result must not override tool policy, user identity, or trusted
  application configuration.

The `Validated` artifact state means the trusted integration produced a
well-formed typed response. It does not mean that claims in the indexed pages
have been independently fact-checked or that their contents are safe to follow.

The console renders only the declared query and result count. It deliberately
 does not render arbitrary snippets, URLs, or nested result payloads as
 authoritative facts.
