use reqwest::header::ORIGIN;
use rmcp::{
    ClientHandler, ServiceExt,
    model::*,
    service::ClientServiceExt,
    service::{ClientLifecycleMode, RequestContext, RoleClient},
};
use serde_json::json;
use url::Url;
use wol_popup_secrets_to_ai::{SecretService, mcp::PopupSecretsServer};

const FAKE_SECRET: &str = "fake-secret-native-mcp-2026";

#[derive(Clone)]
struct UrlElicitationClient;

impl ClientHandler for UrlElicitationClient {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::new(
            ClientCapabilities::builder()
                .enable_elicitation_with(
                    ElicitationCapability::new().with_url(UrlElicitationCapability::new()),
                )
                .build(),
            Implementation::new("native-2026-test", "0"),
        )
        .with_protocol_version(ProtocolVersion::V_2026_07_28)
    }

    async fn create_elicitation(
        &self,
        request: ElicitRequestParams,
        _context: RequestContext<RoleClient>,
    ) -> Result<ElicitResult, ErrorData> {
        let ElicitRequestParams::UrlElicitationParams { url, .. } = request else {
            return Err(ErrorData::invalid_params("expected URL elicitation", None));
        };
        let parsed = Url::parse(&url).map_err(|error| {
            ErrorData::invalid_params(format!("invalid elicitation URL: {error}"), None)
        })?;
        let response = reqwest::Client::new()
            .post(url)
            .header(ORIGIN, parsed.origin().ascii_serialization())
            .form(&[("action", "save"), ("TEST_TOKEN", FAKE_SECRET)])
            .send()
            .await
            .map_err(|error| ErrorData::internal_error(error.to_string(), None))?;
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(ErrorData::internal_error("popup submission failed", None));
        }
        if !body.contains("Secret salvati") {
            return Err(ErrorData::internal_error(
                format!("popup did not confirm saving: {body}"),
                None,
            ));
        }
        Ok(ElicitResult::new(ElicitationAction::Accept))
    }
}

#[tokio::test]
async fn native_url_elicitation_completes_with_structured_output() {
    let temporary = tempfile::tempdir().unwrap();
    let (server_transport, client_transport) = tokio::io::duplex(64 * 1024);
    let server = PopupSecretsServer::new(SecretService::new(temporary.path()).unwrap());
    tokio::spawn(async move {
        let service = server.serve(server_transport).await.unwrap();
        let _ = service.waiting().await;
    });
    let client = UrlElicitationClient
        .serve_with_lifecycle(
            client_transport,
            ClientLifecycleMode::Discover {
                preferred_versions: vec![ProtocolVersion::V_2026_07_28],
            },
        )
        .await
        .unwrap();

    let tools = client.list_tools(Default::default()).await.unwrap();
    let request_tool = tools
        .tools
        .iter()
        .find(|tool| tool.name == "request_secrets")
        .unwrap();
    assert!(request_tool.output_schema.is_some());

    let arguments = json!({
        "fields": [{"name": "TEST_TOKEN", "description": "Native MCP 2026 test"}],
        "reason": "Verify native URL elicitation",
        "wait": true,
        "timeout_seconds": 5,
        "open_browser": false,
        "language": "it"
    })
    .as_object()
    .unwrap()
    .clone();
    let result = client
        .call_tool(CallToolRequestParams::new("request_secrets").with_arguments(arguments))
        .await
        .unwrap();
    let structured = result.structured_content.as_ref().unwrap();
    assert_eq!(structured["status"], "ready");
    assert_eq!(structured["names"][0], "TEST_TOKEN");
    assert!(structured.get("url").is_some_and(|url| url.is_null()));
    assert!(
        !serde_json::to_string(&result)
            .unwrap()
            .contains(FAKE_SECRET)
    );

    client.cancel().await.unwrap();
}
