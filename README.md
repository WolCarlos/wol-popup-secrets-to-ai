# wol-popup-secrets-to-ai

**English** | [Italiano](README.it.md)

A local Rust CLI, coding-agent skill and optional MCP server that lets an AI agent **request project secrets without receiving their values**. The user enters credentials in a loopback browser popup; the agent receives only names and request metadata, and can inject the stored values into trusted commands as environment variables.

## AI-agent quickstart: start here

An AI coding agent given only this repository's URL has everything needed to install and configure the tool. Replace `<TARGET_PROJECT>` with the absolute path of the user's project. Do not use the tool repository as the target project.

### 1. Install the CLI

Prerequisites: Git and Rust 1.88 or newer. Install Rust from https://rustup.rs/ if needed, then restart the terminal.

Clone and install from the repository:

```sh
git clone https://github.com/WolCarlos/wol-popup-secrets-to-ai wol-popup-secrets-to-ai
cd wol-popup-secrets-to-ai
cargo install --path . --locked
```

Alternatively, install the executable directly from Git without cloning:

```sh
cargo install --git https://github.com/WolCarlos/wol-popup-secrets-to-ai --locked
```

Verify the installation:

```sh
wol-popup-secrets-to-ai --version
```

If the command is not found, add Cargo's bin directory to `PATH`: `$HOME/.cargo/bin` on Linux/macOS or `%USERPROFILE%\.cargo\bin` on Windows. Restart the harness after changing `PATH`.

### 2. Initialize the target project

```sh
wol-popup-secrets-to-ai init --project <TARGET_PROJECT>
```

This creates `.wol-popup-secrets-to-ai/` and adds `/.wol-popup-secrets-to-ai/` to the target project's `.gitignore`. A second ignore file inside the directory provides defense in depth.

Verify the exclusion before storing real credentials:

```sh
cd <TARGET_PROJECT>
git check-ignore .wol-popup-secrets-to-ai/secrets.json
```

The command must print the ignored path. Do not continue if it does not.

### 3. Give the agent exact operating instructions

Append the complete contents of [`AGENTS.template.md`](AGENTS.template.md) to the target project's `AGENTS.md`. If the file does not exist, copy the template as `AGENTS.md`. **Do not overwrite existing project instructions.**

These instructions tell the agent when to request credentials, how to resume a request and how to run commands without reading secret values.

### 4. Install the skill, if supported

The repository includes a thin skill at `.agents/skills/wol-popup-secrets-to-ai/SKILL.md`. Copy the whole `wol-popup-secrets-to-ai` folder into the target project's `.agents/skills/` directory or the harness's documented skills directory.

The skill uses the blocking CLI and does not require MCP. If the harness does not support skills, the `AGENTS.md` instructions plus the CLI are sufficient.

### 5. Optionally configure MCP

MCP adds standard tool discovery, asynchronous requests, status recovery and completion notifications. It is optional.

Run one server per target project using this generic stdio configuration:

```json
{
  "mcpServers": {
    "wol-popup-secrets": {
      "command": "wol-popup-secrets-to-ai",
      "args": ["--language", "it", "mcp", "--project", "<TARGET_PROJECT>"]
    }
  }
}
```

Adapt the top-level shape to the harness's MCP configuration documentation, then restart or reconnect the harness. On Windows, use the full executable path if needed and escape backslashes in JSON, for example `C:\\Users\\me\\.cargo\\bin\\wol-popup-secrets-to-ai.exe`.

The server must run on the same machine as the user's browser. It is a local development tool, not a remote multi-user secret service.

### 6. Verify the setup

List stored names without exposing values:

```sh
wol-popup-secrets-to-ai list --project <TARGET_PROJECT>
```

Request fake credentials for an end-to-end test:

```sh
wol-popup-secrets-to-ai --language it request \
  --project <TARGET_PROJECT> \
  --name DEMO_API_KEY \
  --reason "Local setup test; enter a fake value"
```

The browser must open a local form. After submission, the command must return `status: "ready"` and the name `DEMO_API_KEY`, never the entered value. Remove the test value afterwards:

```sh
wol-popup-secrets-to-ai remove --project <TARGET_PROJECT> --name DEMO_API_KEY
```

## Daily use

### CLI

Request one or more secrets and wait:

```sh
wol-popup-secrets-to-ai --language it request \
  --project <TARGET_PROJECT> \
  --name OPENAI_API_KEY \
  --name ORGANIZATION_ID \
  --reason "Run the provider integration tests"
```

Run a trusted command with injected environment variables:

```sh
wol-popup-secrets-to-ai run \
  --project <TARGET_PROJECT> \
  --name OPENAI_API_KEY \
  -- cargo test --test provider_integration
```

The executable receives `OPENAI_API_KEY` in its environment. Direct occurrences of stored values are redacted from captured stdout and stderr.

### MCP tools

| Tool | Purpose |
| --- | --- |
| `request_secrets` | Collect one or more values through the local popup |
| `wait_for_secrets` | Wait for or inspect a request without reading values |
| `list_secret_requests` | List request metadata and statuses |
| `list_secrets` | List stored names only |
| `run_with_secrets` | Inject selected names into a trusted executable's environment |

Blocking request example:

```json
{
  "fields": [
    {"name": "OPENAI_API_KEY", "description": "Used by the integration tests"},
    {"name": "ORGANIZATION_ID", "description": "Provider organization"}
  ],
  "reason": "Run the provider integration tests",
  "wait": true,
  "timeout_seconds": 600,
  "language": "it"
}
```

All requested values are required on first use. For an existing secret, a blank field preserves the current value.

For asynchronous collection, set `wait: false`, retain the returned `request_id` and continue other work. Completion emits an MCP `notifications/message` event with `event: "secrets_ready"`; cancellation and failure emit `secrets_cancelled` and `secrets_failed`.

MCP notification handling is client-specific: a server cannot force every harness to enqueue a model prompt. The portable resume mechanism is `wait_for_secrets` with the `request_id`. `list_secret_requests` recovers pending request IDs and statuses.

Run command example:

```json
{
  "names": ["OPENAI_API_KEY"],
  "program": "cargo",
  "args": ["test", "--test", "provider_integration"],
  "cwd": "crates/provider",
  "timeout_seconds": 600
}
```

`run_with_secrets` invokes an executable directly, not a shell command string. Its working directory is the target project root or a verified subdirectory.

## Languages

The popup supports Italian (`it`), English (`en`) and Spanish (`es`). Set the CLI or MCP server default with `--language`, or override it per MCP request with the `language` field. The skill and `AGENTS.md` template select the language from the conversation.

## Security guarantees and limits

- Secret values are submitted directly to a server bound to `127.0.0.1`; they never appear in CLI or MCP results.
- There is intentionally no `get_secret` command or tool.
- Values are stored in `.wol-popup-secrets-to-ai/secrets.json` inside the target project.
- Writes are atomic and protected by an inter-process lock. Files use mode `0600` and the directory uses `0700` on Unix. On Windows, normal project-directory ACLs apply.
- The popup validates `Host`, handles browser origin variations, rejects cross-site requests, uses a random unguessable URL, disables caching and sends a restrictive Content Security Policy.
- Closing the MCP server discards pending popups, not saved secrets.
- A wait timeout does not cancel the popup; use its Cancel button.
- At most 32 fields and 64 KiB per value are accepted.

**The store is plaintext at rest.** Git exclusion is not encryption. Protect the project directory and do not synchronize it to untrusted locations.

**A child process can always reveal, transform or exfiltrate its own environment.** Run only trusted commands. Output redaction prevents accidental direct disclosure; it is not a security boundary against malicious code.

Never put credentials in popup reasons, descriptions, command arguments, source code, logs, commits or documentation.

## Troubleshooting

- **Browser does not open:** open the returned loopback URL manually. It contains a request capability token, not a secret value.
- **Request timed out:** the popup remains pending. Complete it and call `wait_for_secrets` again through MCP, or start a new CLI request after the previous one ends.
- **MCP tools are missing:** verify the executable path, restart the harness and inspect its MCP logs. The CLI workflow remains available.
- **Secrets might be tracked:** stop and run the `git check-ignore` command from the setup section. Do not commit the storage directory.
- **Remote browser or headless environment:** use a local port-forward only if you understand the exposure. The intended setup runs the tool and browser on the same workstation.

## Development

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
cargo doc --no-deps
```

CI runs formatting, Clippy and tests on Linux, Windows and macOS.

## License

MIT
