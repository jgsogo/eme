# GitHub App integration

EME connects to GitHub through a GitHub App. The App installation is the API authorization boundary; EME repository selection and per-agent tool allow-lists provide additional authorization layers.

## GitHub App configuration

Create a GitHub App and configure these user permissions:

| Permission | Access | Used by |
|---|---|---|
| Metadata | Read-only | Repository discovery and metadata |
| Contents | Read-only | Reading repository files |
| Issues | Read and write | Listing, reading, creating, updating and commenting on issues |
| Pull requests | Read and write | Listing, reading, creating, reviewing and inspecting pull requests |

The current integration does not require webhooks.

Set the GitHub App **Callback URL** to:

`http://localhost:3000/integrations/github/oauth/callback`

for local development, or the corresponding public HTTPS URL in a deployed environment. The callback must point to the EME server. The GitHub App installation URL is generated from `GITHUB_APP_SLUG`.

Install the App on the GitHub user or organization accounts whose repositories should be available to EME. OAuth authorization and App installation are separate steps; both are required.

## Server environment

Configure these variables on the EME server:

- `GITHUB_APP_ID`: numeric GitHub App ID.
- `GITHUB_APP_CLIENT_ID`: GitHub App OAuth client ID.
- `GITHUB_APP_CLIENT_SECRET`: GitHub App OAuth client secret.
- `GITHUB_APP_PRIVATE_KEY`: contents of the GitHub App PEM private key. Literal `\n` sequences are converted to newlines.
- `GITHUB_APP_REDIRECT_URI`: exact callback URL registered in the GitHub App.
- `GITHUB_APP_SLUG`: App slug, used to build the installation link.
- `EME_CREDENTIAL_ENCRYPTION_KEY`: 32-byte key encoded as 64 hexadecimal characters. The same key is used by the existing encrypted external-connection store.

The GitHub integration remains disabled when its App credentials are absent. Do not expose the private key, client secret, or user tokens to the browser or agent models.

## Connection and repository policy

1. A signed-in EME user starts OAuth. EME persists a short-lived, single-use state bound to that user.
2. The callback consumes the state, exchanges the authorization code, and verifies the GitHub identity through `GET /user`.
3. The user installs the GitHub App on an account or organization.
4. EME discovers installations and repositories through the user's encrypted GitHub user authorization.
5. The user selects repositories and grants EME read and/or write access per repository. Write access always implies read access.
6. Agent tools use short-lived installation tokens cached in memory until shortly before expiry. User authorization tokens are encrypted at rest and refreshed when GitHub has issued expiring user tokens.

Every tool invocation checks the authenticated EME user, selected repository, active GitHub connection, and requested read/write permission. The agent's configured tool allow-list remains a separate authorization check. GitHub App permissions alone never grant an agent access to a repository.

## Available agent tools

Read-oriented tools:

- `github.repository.get_file`
- `github.repository.get`
- `github.issue.list`
- `github.issue.get`
- `github.pull_request.list`
- `github.pull_request.get`
- `github.pull_request.get_diff`
- `github.pull_request.list_files`
- `github.pull_request.list_reviews`

Write-oriented tools:

- `github.issue.create`
- `github.issue.update`
- `github.issue.comment`
- `github.pull_request.create`
- `github.pull_request.review`

Write tools require EME write permission for the selected repository and must also be enabled in the agent's tool allow-list. Keep write tools out of read-only agents.
