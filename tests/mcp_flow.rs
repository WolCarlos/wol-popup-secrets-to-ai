use std::{process::Stdio, time::Duration};

use reqwest::header::ORIGIN;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{ChildStdin, Command},
    time::timeout,
};
use url::Url;

const FAKE_SECRET: &str = "fake-secret-that-must-not-enter-mcp";

#[tokio::test]
async fn full_stdio_mcp_flow_never_returns_the_secret() {
    let temporary = tempfile::tempdir().unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_wol-popup-secrets-to-ai"));
    command
        .arg("mcp")
        .arg("--project")
        .arg(temporary.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = command.spawn().unwrap();
    let mut input = child.stdin.take().unwrap();
    let output = BufReader::new(child.stdout.take().unwrap());
    let mut lines = output.lines();
    let mut transcript = Vec::new();

    send(
        &mut input,
        &json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "integration-test", "version": "0"}
            }
        }),
    )
    .await;
    read_response(&mut lines, 1, &mut transcript).await;
    send(
        &mut input,
        &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    )
    .await;

    send(
        &mut input,
        &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
    )
    .await;
    let tools = read_response(&mut lines, 2, &mut transcript).await;
    let names = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect::<Vec<_>>();
    for expected in [
        "request_secrets",
        "wait_for_secrets",
        "list_secret_requests",
        "list_secrets",
        "run_with_secrets",
    ] {
        assert!(names.contains(&expected));
    }

    send(
        &mut input,
        &json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {
                "name": "request_secrets",
                "arguments": {
                    "fields": [{"name": "TEST_TOKEN", "description": "Integration test"}],
                    "reason": "Verify the MCP boundary",
                    "wait": false,
                    "open_browser": false,
                    "language": "it"
                }
            }
        }),
    )
    .await;
    let created = read_response(&mut lines, 3, &mut transcript).await;
    let metadata = tool_json(&created);
    let request_id = metadata["request_id"].as_str().unwrap();
    let url = metadata["url"].as_str().unwrap();
    assert!(!url.contains(FAKE_SECRET));

    let parsed = Url::parse(url).unwrap();
    let popup = reqwest::get(url).await.unwrap().text().await.unwrap();
    assert!(popup.contains("Salva secret"));
    reqwest::Client::new()
        .post(url)
        .header(ORIGIN, parsed.origin().ascii_serialization())
        .form(&[("action", "save"), ("TEST_TOKEN", FAKE_SECRET)])
        .send()
        .await
        .unwrap();

    send(
        &mut input,
        &json!({
            "jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": {
                "name": "wait_for_secrets",
                "arguments": {"request_id": request_id, "timeout_seconds": 5}
            }
        }),
    )
    .await;
    let completed = read_response(&mut lines, 4, &mut transcript).await;
    assert_eq!(tool_json(&completed)["status"], "ready");

    send(
        &mut input,
        &json!({
            "jsonrpc": "2.0", "id": 5, "method": "tools/call",
            "params": {"name": "list_secrets", "arguments": {}}
        }),
    )
    .await;
    let listed = read_response(&mut lines, 5, &mut transcript).await;
    assert_eq!(tool_json(&listed)["names"][0], "TEST_TOKEN");

    #[cfg(windows)]
    let approval = Command::new(env!("CARGO_BIN_EXE_wol-popup-secrets-to-ai"))
        .args(["approve-command", "--project"])
        .arg(temporary.path())
        .args(["--program", "cmd"])
        .output()
        .await
        .unwrap();
    #[cfg(not(windows))]
    let approval = Command::new(env!("CARGO_BIN_EXE_wol-popup-secrets-to-ai"))
        .args(["approve-command", "--project"])
        .arg(temporary.path())
        .args(["--program", "sh"])
        .output()
        .await
        .unwrap();
    assert!(approval.status.success());

    #[cfg(windows)]
    let (program, args) = ("cmd", json!(["/c", "echo %TEST_TOKEN%"]));
    #[cfg(not(windows))]
    let (program, args) = ("sh", json!(["-c", "printf %s \"$TEST_TOKEN\""]));
    send(
        &mut input,
        &json!({
            "jsonrpc": "2.0", "id": 6, "method": "tools/call",
            "params": {
                "name": "run_with_secrets",
                "arguments": {
                    "names": ["TEST_TOKEN"], "program": program,
                    "args": args, "timeout_seconds": 10
                }
            }
        }),
    )
    .await;
    let executed = read_response(&mut lines, 6, &mut transcript).await;
    let command_result = tool_json(&executed);
    assert_eq!(command_result["success"], true);
    assert!(
        command_result["stdout"]
            .as_str()
            .unwrap()
            .contains("[REDACTED]")
    );
    assert!(transcript.iter().any(|line| line.contains("secrets_ready")));
    assert!(!transcript.join("\n").contains(FAKE_SECRET));

    child.kill().await.unwrap();
}

async fn send(input: &mut ChildStdin, value: &Value) {
    let mut encoded = serde_json::to_vec(value).unwrap();
    encoded.push(b'\n');
    input.write_all(&encoded).await.unwrap();
    input.flush().await.unwrap();
}

async fn read_response(
    lines: &mut Lines<BufReader<tokio::process::ChildStdout>>,
    id: i64,
    transcript: &mut Vec<String>,
) -> Value {
    timeout(Duration::from_secs(15), async {
        loop {
            let line = lines
                .next_line()
                .await
                .unwrap()
                .expect("MCP server closed stdout");
            assert!(!line.contains(FAKE_SECRET));
            transcript.push(line.clone());
            let value: Value = serde_json::from_str(&line).unwrap();
            if value["id"] == id {
                assert!(value.get("error").is_none(), "MCP error: {value}");
                return value;
            }
        }
    })
    .await
    .expect("timed out waiting for MCP response")
}

fn tool_json(response: &Value) -> Value {
    let text = response["result"]["content"][0]["text"].as_str().unwrap();
    serde_json::from_str(text).unwrap()
}
