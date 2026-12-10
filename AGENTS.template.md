<!-- wol-popup-secrets-to-ai:start -->
## Project secrets with wol-popup-secrets-to-ai

Repository: https://github.com/WolCarlos/wol-popup-secrets-to-ai

Use `wol-popup-secrets-to-ai` whenever a task requires API keys, tokens, passwords, or other credentials. Never ask the user to paste secret values into chat, tool arguments, source code, logs, commits, or documentation.

### Safety rules

- Never read, print, or copy files inside `.wol-popup-secrets-to-ai/`.
- Never inspect environment variables to discover their values.
- Use only environment-variable-style secret names, such as `OPENAI_API_KEY`.
- Include only non-sensitive text in popup reasons and descriptions.
- Inject credentials only into trusted commands that require them. Output redaction reduces accidental disclosure but does not make untrusted code safe.
- Use the absolute path of the user's target project, not the tool repository, as the project root.
- Select the popup language from the conversation: `it`, `en`, `es`, or `auto` for browser detection.
- The store is encrypted with a project key in the operating-system keyring; do not attempt to access that key.

### Preferred MCP flow

If the MCP tools `request_secrets`, `wait_for_secrets`, `list_secrets`, and `run_with_secrets` are available:

1. Call `list_secrets` when existing names are sufficient.
2. For missing credentials, call `request_secrets` with all required `fields`, a non-sensitive `reason`, and the desired `language`.
3. Use `wait: true` when the credentials are needed immediately. Use `wait: false` to continue other work, retain the returned `request_id`, and call `wait_for_secrets` before the dependent task or after a completion notification.
4. Continue only when the status is `ready`. A timeout leaves the request pending; do not retry in a tight loop. On cancellation or failure, stop or ask the user how to proceed.
5. Call `run_with_secrets` with the required `names`, the executable `program`, individual `args`, and an optional project-relative `cwd`.

### CLI fallback

If MCP is unavailable but shell execution is available, use the CLI. Request all missing values in one blocking popup:

```sh
wol-popup-secrets-to-ai --language it request \
  --project <ABSOLUTE_PROJECT_ROOT> \
  --name <SECRET_NAME> \
  --reason "<NON_SENSITIVE_REASON>"
```

Repeat `--name` for multiple secrets. Parse only the JSON metadata on stdout and continue only on `status: "ready"`.

List stored names without reading values:

```sh
wol-popup-secrets-to-ai list --project <ABSOLUTE_PROJECT_ROOT>
```

Run a trusted command with selected secrets injected under the same environment-variable names:

```sh
wol-popup-secrets-to-ai run \
  --project <ABSOLUTE_PROJECT_ROOT> \
  --name <SECRET_NAME> \
  -- <PROGRAM> <ARG_1> <ARG_2>
```

If the executable or MCP tools are unavailable, follow https://github.com/WolCarlos/wol-popup-secrets-to-ai for installation and setup instructions. Do not work around a missing installation by asking the user for credentials in chat.

Before `run` or `run_with_secrets`, ensure the executable has been explicitly approved by the user with `wol-popup-secrets-to-ai approve-command --project <ABSOLUTE_PROJECT_ROOT> --program <PROGRAM>`. Never approve a program on the user's behalf.
<!-- wol-popup-secrets-to-ai:end -->
