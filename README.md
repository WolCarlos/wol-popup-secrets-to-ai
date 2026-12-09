# popup-secrets-to-ai

A local Rust MCP server and CLI that lets a coding agent **request project secrets without receiving their values**. The user enters credentials in a loopback browser popup; the agent receives only request metadata and can inject the stored values into trusted child processes as environment variables.

## CLI, skill, or MCP?

The **Rust CLI is the core** and is enough for any harness that can execute shell commands. A thin project-level skill is included at `.agents/skills/popup-secrets-to-ai/SKILL.md` for skill-compatible agents; copy that folder into the harness's skill directory. The skill uses a blocking CLI request and needs no MCP support.

The **optional MCP server** adds standard tool discovery, non-blocking requests, status recovery and completion notifications for MCP-compatible harnesses. MCP is not required and notifications cannot force every client to enqueue a model prompt.

## Guarantees and limits

- Secret values are submitted directly to a server bound to `127.0.0.1`; they never appear in MCP tool results.
- There is intentionally no `get_secret` tool or CLI command.
- Values are stored in `.popup-secrets-to-ai/secrets.json` inside the selected project.
- Initialization adds `/.popup-secrets-to-ai/` to the project `.gitignore` and creates a second ignore file inside the storage directory.
- Writes are atomic and protected by an inter-process lock. Files use mode `0600` and the directory uses `0700` on Unix. On Windows, normal project-directory ACLs apply.
- The popup validates the `Host` and `Origin` headers, uses a random unguessable URL, disables caching, and sends a restrictive Content Security Policy.
- `run_with_secrets` redacts direct occurrences of stored values from captured output.

**The store is plaintext at rest.** Git exclusion is not encryption. Back up or protect the project directory appropriately and do not synchronize it to untrusted locations.

**A child process can always reveal, transform, or exfiltrate its own environment.** Run only trusted commands. Output redaction prevents accidental direct disclosure; it is not a security boundary against malicious code.

## Build and install

Rust 1.88 or newer is required.

```sh
cargo build --release
cargo install --path .
```

For development:

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

## MCP configuration

Run one server per project. The generic MCP stdio configuration is:

```json
{
  "mcpServers": {
    "popup-secrets": {
      "command": "popup-secrets-to-ai",
      "args": ["--language", "it", "mcp", "--project", "/absolute/path/to/the/project"]
    }
  }
}
```

On Windows, use the full executable path if needed and escape backslashes in JSON, for example `C:\\Users\\me\\.cargo\\bin\\popup-secrets-to-ai.exe`.

The server must run on the same machine as the user's browser. It is a local development tool, not a remote multi-user secret service.

### Blocking flow

The agent calls `request_secrets` with `wait: true` (the default). The tool opens the browser and waits until the user saves or cancels. A timeout leaves the request pending so the user can still finish.

```json
{
  "fields": [
    {"name": "OPENAI_API_KEY", "description": "Used by the integration tests"},
    {"name": "ORGANIZATION_ID", "description": "Optional provider organization"}
  ],
  "reason": "Run the provider integration tests",
  "wait": true,
  "timeout_seconds": 600,
  "language": "it"
}
```

All requested values are required on first use. For an existing secret, a blank field preserves the current value.

The popup supports English (`en`), Italian (`it`) and Spanish (`es`). Set the server default with the global `--language` option or override it per MCP request with `language`.

### Asynchronous flow

Set `wait: false` to receive a `request_id` immediately and continue other work. After the user submits the form, the server emits an MCP `notifications/message` event with `event: "secrets_ready"` and metadata only. Cancellation and failure emit corresponding `secrets_cancelled` and `secrets_failed` events.

MCP notification handling is client-specific: a server cannot force every harness to enqueue a model prompt. Clients that surface the notification can resume automatically. Otherwise, the agent calls `wait_for_secrets` with the `request_id`; this is the portable, guaranteed resume mechanism. `list_secret_requests` recovers pending request IDs and statuses.

### Available tools

| Tool | Purpose |
| --- | --- |
| `request_secrets` | Collect one or more values through the local popup |
| `wait_for_secrets` | Wait for or inspect a request without reading values |
| `list_secret_requests` | List request metadata and statuses |
| `list_secrets` | List stored names only |
| `run_with_secrets` | Inject selected names into a trusted executable's environment |

`run_with_secrets` invokes an executable directly, not a shell command string. Its working directory is the project root or a verified subdirectory.

Example tool arguments:

```json
{
  "names": ["OPENAI_API_KEY"],
  "program": "cargo",
  "args": ["test", "--test", "provider_integration"],
  "cwd": "crates/provider",
  "timeout_seconds": 600
}
```

## CLI

Initialize a project:

```sh
popup-secrets-to-ai init --project /path/to/project
```

Request one or more secrets and wait:

```sh
popup-secrets-to-ai --language it request \
  --project /path/to/project \
  --name OPENAI_API_KEY \
  --name ORGANIZATION_ID \
  --reason "Run the provider integration tests"
```

List names only:

```sh
popup-secrets-to-ai list --project /path/to/project
```

Run a command with injected environment variables:

```sh
popup-secrets-to-ai run \
  --project /path/to/project \
  --name OPENAI_API_KEY \
  -- cargo test --test provider_integration
```

Remove a value:

```sh
popup-secrets-to-ai remove --project /path/to/project --name OPENAI_API_KEY
```

## Operational notes

- Closing the MCP server discards pending popups, not saved secrets.
- A wait timeout does not cancel the popup. Use the popup's Cancel button to cancel it.
- Do not put credentials in `reason`, descriptions, command arguments, source code, or documentation.
- Secret names are restricted to environment-variable syntax to prevent path traversal and ambiguous injection.
- The popup accepts at most 32 fields, 64 KiB per value, and bounded request bodies.

## License

MIT
