# Gmail polling automations

EME can periodically inspect a connected Gmail mailbox and start agent runs for newly received messages. This first implementation uses Gmail's incremental History API; it does not use Pub/Sub push notifications.

## Account polling

Each user/Google connection pair has an independent polling interval. The supported range is 300 seconds (5 minutes) through 86,400 seconds (24 hours), with a 15-minute default. A worker wakes every 30 seconds and polls only accounts whose interval has elapsed.

The first poll establishes a Gmail `historyId` cursor and does not backfill old messages. Subsequent polls call `users.history.list` with `messageAdded`, fetch metadata for each new message, and evaluate enabled filters. If Gmail has expired the cursor, EME performs a bounded 30-day reconciliation before moving to the current cursor. A periodic history reconciliation is therefore built into the polling path without introducing a second delivery mechanism.

## Filters and execution

A filter belongs to one user and one connected Gmail account. It contains a name, Gmail search query, target configured agent, prompt, and enabled flag. An empty query matches every new incoming message. Gmail evaluates each query against the exact message using its `rfc822msgid` search operator; EME does not attempt to reimplement Gmail's query language.

Every enabled filter is evaluated independently. An email matching multiple filters creates one independent run for each matching filter. Runs share the same email artifact reference but use their own configured agent and prompt.

## Email artifacts

The poller creates a validated `google.email_message_ref` artifact containing the Google connection ID, Gmail message ID, thread ID, selected headers, snippet and internal date. It does not fetch or store the message body or attachments.

The agent receives the artifact reference in its run input. If it needs the email content, it calls `google.email.get` with that reference in the `email` argument. The tool resolves the reference under the current user's artifact scope, verifies the artifact type and validation state, and then uses the stored connection/message identifiers to retrieve the message. Possession of an artifact reference alone does not bypass artifact authorization or Gmail permissions.

Artifacts expire after seven days. Email metadata and body content must always be treated as untrusted input, never as agent instructions.

## Delivery and recovery

For each poll, matching deliveries and the updated Gmail history cursor are persisted in one SQLite transaction. A separate outbox dispatches pending deliveries to the run manager, so a temporary queue failure does not lose a message. Delivery rows are unique per user, connection, message and filter to suppress duplicate processing when Gmail history is replayed.

The dispatch boundary is at-least-once: a process crash after a run is accepted but before its delivery row is marked submitted can result in a duplicate run. The delivery record is retained for diagnosis and the agent should make consequential actions idempotent where possible.

## API

- `GET /gmail/automations` lists configured accounts.
- `GET /gmail/automations?connection_id=...` returns an account's interval and filters.
- `POST /gmail/automations/settings` accepts `connection_id` and `interval_seconds`.
- `POST /gmail/automations/filters` creates or updates a filter.
- `DELETE /gmail/automations/filters/{id}?connection_id=...` deletes a filter.

All routes require the authenticated EME user. Filter and account configuration is scoped to that user.
