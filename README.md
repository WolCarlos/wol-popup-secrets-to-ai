# wol-popup-secrets-to-ai

**English** | [Italiano](README.it.md)

A local Rust CLI, coding-agent skill and optional MCP server that lets an AI agent **request project secrets without receiving their values**. The user enters credentials in a loopback browser popup; the agent receives only names and request metadata. Approved commands receive secrets as environment variables.

Version 0.2 includes native MCP `2026-07-28` URL elicitation, encrypted storage, lifecycle commands, native installers, MCPB bundles, real-browser tests and signed releases.

## AI-agent quickstart

An agent given only this repository URL can install and configure everything. Replace `<TARGET_PROJECT>` with the absolute path of the **user's project**, not this tool repository.

### 1. Install without Rust

Linux/macOS:

```sh
curl -fsSL https://raw.githubusercontent.com/WolCarlos/wol-popup-secrets-to-ai/main/scripts/install.sh | sh
```

Windows PowerShell:

```powershell
irm https://raw.githubusercontent.com/WolCarlos/wol-popup-secrets-to-ai/main/scripts/install.ps1 | iex
```

Installers download the matching native binary, verify SHA-256 before extraction and verify the Cosign signature when `cosign` is installed. They do not require Node, Python or Rust.

Verify:

```sh
wol-popup-secrets-to-ai --version
```

If the command is not found, restart the terminal or add the installer-reported directory to `PATH`.

### 2. Configure the target project

```sh
wol-popup-secrets-to-ai --language auto setup \
  --project <TARGET_PROJECT> \
  --with-skill \
  --with-mcp
```

`setup` performs an idempotent configuration:

- creates `.wol-popup-secrets-to-ai/` and its Git exclusions;
- inserts a marker-delimited instruction block in `AGENTS.md`, preserving other instructions;
- installs the project skill when `--with-skill` is present;
- writes `.mcp.json` when `--with-mcp` is present, preserving other MCP servers and creating timestamped backups;
- embeds the current executable path and selected language.

Use `--with-mcp path/to/config.json` for a different MCP file. The flag defaults to `.mcp.json` in the target project. Adapt that file to the harness if it uses a different location, then restart the harness.

### 3. Verify installation

```sh
wol-popup-secrets-to-ai doctor --project <TARGET_PROJECT> --mcp-config <TARGET_PROJECT>/.mcp.json
git -C <TARGET_PROJECT> check-ignore .wol-popup-secrets-to-ai/secrets.json
```

`doctor` checks the project, keyring decryption, encrypted format, Git rules, `AGENTS.md`, skill, approved programs and optional MCP configuration. `git check-ignore` must print the ignored path.

### 4. Test with fake credentials

```sh
wol-popup-secrets-to-ai --language auto request \
  --project <TARGET_PROJECT> \
  --name DEMO_API_KEY \
  --reason "SOLO TEST: enter a fake value"
```

The browser must show the local popup. After submission, the CLI returns `status: "ready"` and the name only. Remove the fake value:

```sh
wol-popup-secrets-to-ai remove --project <TARGET_PROJECT> --name DEMO_API_KEY
```

## Installation alternatives

### Cargo

Rust 1.88+ is required only for source builds:

```sh
cargo install --git https://github.com/WolCarlos/wol-popup-secrets-to-ai --locked
```

### MCPB

Each release includes platform-specific `.mcpb` bundles for Windows, macOS and Linux. Install the matching bundle in a compatible desktop host and select the target project root. MCPB uses the same native binary and stdio tools; it provides no sandbox, so path validation and command approval remain mandatory.

### Release integrity

Releases include:

- native archives and MCPB bundles;
- `SHA256SUMS`;
- Cosign `.sigstore.json` bundles with signatures and certificates;
- build-provenance attestations;
- SHA-256 sidecars from the build jobs.

Verify Cosign assets with the identity `https://github.com/WolCarlos/wol-popup-secrets-to-ai/` and OIDC issuer `https://token.actions.githubusercontent.com`.

## Daily CLI use

### Request secrets

Required fields:

```sh
wol-popup-secrets-to-ai --language auto request \
  --project <TARGET_PROJECT> \
  --name OPENAI_API_KEY \
  --name ORGANIZATION_ID \
  --reason "Run provider integration tests"
```

Optional and multiline fields:

```sh
wol-popup-secrets-to-ai request \
  --project <TARGET_PROJECT> \
  --name REQUIRED_TOKEN \
  --optional-name OPTIONAL_TOKEN \
  --multiline-name PRIVATE_CERT \
  --reason "Add provider credentials"
```

MCP fields also accept `required: false` and `multiline: true`.

The popup supports Italian, English and Spanish. `--language auto` follows the browser's `Accept-Language`; `it`, `en` and `es` force a language. Values can be revealed with the local Show/Hide control. Multiline fields support certificates and PEM keys.

### Import a local `.env`

Use the popup's **Import .env** field. The local server reads the file directly; the agent never receives its path contents or values. Files must be at most 1 MiB and contain at most 32 valid entries. Imports replace existing values only after explicit confirmation.

### Approve and run commands

No executable is approved by default. The user must explicitly run:

```sh
wol-popup-secrets-to-ai approve-command \
  --project <TARGET_PROJECT> \
  --program cargo
```

Then execute only that trusted program:

```sh
wol-popup-secrets-to-ai run \
  --project <TARGET_PROJECT> \
  --name OPENAI_API_KEY \
  -- cargo test --test provider_integration
```

Programs must be bare executable names without paths. Direct, base64 and URL-encoded occurrences are redacted from captured output. A child process can still transform or exfiltrate its environment: redaction is not a boundary against malicious code.

### List, remove and update

```sh
wol-popup-secrets-to-ai list --project <TARGET_PROJECT>
wol-popup-secrets-to-ai remove --project <TARGET_PROJECT> --name OPENAI_API_KEY
wol-popup-secrets-to-ai update --project <TARGET_PROJECT> --with-skill --with-mcp
wol-popup-secrets-to-ai uninstall --project <TARGET_PROJECT> --mcp-config <TARGET_PROJECT>/.mcp.json
```

`update` refreshes managed instructions, skill and MCP settings. Rerun the platform installer to upgrade the binary. `uninstall` preserves stored secrets unless `--delete-secrets` is explicitly supplied and prints the binary removal command.

## MCP 2026-07-28 and compatibility

Tools:

| Tool | Purpose |
| --- | --- |
| `request_secrets` | Native URL elicitation or compatible popup request |
| `wait_for_secrets` | Wait for or inspect a request without reading values |
| `list_secret_requests` | List request IDs, statuses and names |
| `list_secrets` | List stored names only |
| `run_with_secrets` | Run an approved executable with selected secrets |

Tools provide output schemas and `structuredContent`.

With a client that negotiates `2026-07-28` and declares URL elicitation, `request_secrets` returns an `InputRequiredResult` containing only a loopback URL and an opaque random request ID. The client gathers consent and retries; secret values never pass through MCP. Synchronous calls wait on retry; asynchronous calls return current status and use `wait_for_secrets` later.

Legacy clients use the compatibility popup. Their optional `notifications/message` events are `secrets_ready`, `secrets_cancelled` and `secrets_failed`. Notification forwarding is harness-specific, so the portable resume mechanism remains `wait_for_secrets`.

Example arguments:

```json
{
  "fields": [
    {"name": "OPENAI_API_KEY", "description": "Provider tests", "required": true},
    {"name": "PRIVATE_CERT", "description": "Optional PEM", "required": false, "multiline": true}
  ],
  "reason": "Run provider integration tests",
  "wait": false,
  "timeout_seconds": 600,
  "language": "auto"
}
```

## Storage and security

- The project file is `.wol-popup-secrets-to-ai/secrets.json` and contains only AES-256-GCM ciphertext and a unique nonce.
- A random per-project master key is created in the operating-system keyring. Windows uses Credential Manager, macOS uses Keychain and Linux uses Secret Service or the kernel keyring, depending on the host.
- The project path is bound into the authenticated encryption data, preventing file substitution across projects.
- Legacy plaintext files are read for compatibility and migrated on the next successful write.
- Storage writes are atomic and inter-process locked. Unix uses `0700` for the directory and `0600` for files; Windows applies a user-only ACL.
- There is intentionally no `get_secret` command or tool and no keyring-reading command.
- Popup URLs are random, bound to `127.0.0.1`, protected by Host/origin and Fetch Metadata checks, no-store headers and a restrictive CSP. Automatically opened URLs are not returned to the agent.
- Existing values require explicit overwrite confirmation. Requests expire after 15 minutes and display a readable `410 Gone` page.
- Popup URLs stop working when their process exits; open a fresh request instead of reusing an old tab.

The encrypted file is still sensitive and must remain gitignored. A user or process with access to both the keyring and ciphertext can decrypt secrets. Approve only trusted commands and protect the user account.

## Troubleshooting

- **Command not found:** restart the terminal and verify the installer directory is in `PATH`.
- **Popup does not open:** use the returned loopback URL only in an explicitly non-opening request; do not reuse expired tabs.
- **Program not approved:** ask the user to run `approve-command`; never approve on their behalf.
- **Keyring unavailable:** install/unlock the host secret service or use a supported desktop session. Do not bypass it with plaintext files.
- **Legacy plaintext detected:** save or import a value to migrate, then run `doctor`.
- **MCP tools missing:** verify the executable path and protocol support, then restart the harness. CLI remains available.
- **Secrets may be tracked:** stop and run the `git check-ignore` verification before doing anything else.

## Development and verification

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
cargo doc --no-deps
npm ci
npm audit --audit-level=high
npx playwright install chromium firefox
npm run test:browser
```

Rust tests cover legacy and native MCP flows, encryption, setup lifecycle and popup behavior. Playwright exercises real Chromium and Firefox, including multiline input, reveal controls, `.env` import and overwrite confirmation. Release workflows build four native targets, validate every MCPB manifest and sign artifacts.

## License

MIT
