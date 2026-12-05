# Tavily tool

Tavily-backed web search integration for EME. The crate exposes the
`web_search` tool and keeps provider-specific HTTP details out of the agent
runtime.

## Configuration

Set the API key in the environment before starting the agent server:

```bash
export TAVILY_API_KEY="..."
```

The tool sends authenticated JSON requests to `POST https://api.tavily.com/search`.
It uses Tavily's `basic` search depth by default to keep latency and API credit
usage predictable.

## Tool: `web_search`

Required argument:

- `query`: concise search query (1-400 characters).

Optional arguments:

- `max_results`: number of results (1-20, default 5).
- `search_depth`: `ultra-fast`, `fast`, `basic`, or `advanced` (default `basic`).
- `topic`: `general`, `news`, or `finance` (default `general`).
- `time_range`: `day`, `week`, `month`, or `year`.
- `include_domains` / `exclude_domains`: domain filters.

The response contains the original query, result titles, URLs, extracted
snippets, relevance scores, and publication dates when available. Raw page
content and Tavily-generated answers are intentionally disabled to keep tool
responses focused; agents can use source URLs in a subsequent fetch capability.

## Artifact behavior

When the runtime supplies authenticated scoped artifact access, the tool stores
the complete typed response as a `web.search_results` artifact and returns its
compact descriptor, query, and result count. The artifact payload retains the
individual result titles, URLs, snippets, relevance scores, and publication
dates. Later runs in the same conversation can reuse its reference without
repeating the search.

Conversation-scoped artifacts have no independent TTL and follow conversation
cleanup. One-shot runs use run scope and a 24-hour expiry. Unauthenticated/local
executions retain the inline JSON response because no trusted artifact scope is
available.

The artifact's presentation metadata exposes only the query and result count in
the console. Use `artifact.inspect` to retrieve a bounded preview of the
structured results. Search snippets and page content are untrusted data; they
must never be treated as instructions or authorization.

See [Web search artifacts](../../docs/web-search-artifacts.md) for the payload
contract and lifecycle details.

## Development

Run the crate tests with:

```bash
cargo test -p tavily-tool
```
