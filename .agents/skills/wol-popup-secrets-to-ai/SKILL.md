---
name: wol-popup-secrets-to-ai
description: Request API keys, tokens, passwords or other project credentials from the user through the wol-popup-secrets-to-ai CLI without exposing values in chat or agent context. Use when a coding task needs secrets, when stored secret names must be listed, or when a trusted command must run with credentials injected into its environment.
---

# Request and use project secrets

Use the `wol-popup-secrets-to-ai` executable as the only interface to secret values. Never ask the user to paste credentials into chat and never read `.wol-popup-secrets-to-ai/`.

## Request secrets

1. Determine the project root and the required environment-variable names.
2. Choose the user's language: `it`, `en`, or `es`. Default to the conversation language when supported.
3. Run one blocking request for all required names:

```sh
wol-popup-secrets-to-ai --language it request \
  --project /absolute/project/root \
  --name API_TOKEN \
  --name OTHER_SECRET \
  --reason "Non-sensitive explanation shown in the popup"
```

4. Read only the JSON metadata on stdout. Continue on `status: "ready"`; on `cancelled`, `failed`, or `timed_out`, stop or ask the user how to proceed. Never retry in a tight loop.

If the executable is unavailable, ask the user to install it from this repository with `cargo install --path .` from the repository root.

## Use secrets without reading them

Inject only the required names into a trusted executable:

```sh
wol-popup-secrets-to-ai run \
  --project /absolute/project/root \
  --name API_TOKEN \
  -- program arg1 arg2
```

The program receives each secret as an environment variable with the same name. Direct occurrences of stored values are redacted from captured output, but a child process can transform or exfiltrate its environment; never run untrusted code with credentials.

## Inspect or remove

Use `list --project /absolute/project/root` to obtain names only. Use `remove --project /absolute/project/root --name API_TOKEN` only when the user requests removal.

For asynchronous collection, other work during a pending request, and MCP completion notifications, use the repository's optional MCP server instead of this blocking CLI workflow.
