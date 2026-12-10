use std::path::PathBuf;

use rmcp::{
    ErrorData as McpError, Json, ServerHandler, ServiceExt,
    handler::server::{router::tool::ToolRouter, tool::ToolCallContext, wrapper::Parameters},
    model::*,
    schemars::JsonSchema,
    service::{Peer, RequestContext, RoleServer},
    tool, tool_handler, tool_router,
    transport::stdio,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    model::{Language, RequestSnapshot, RequestStatus, SecretField},
    service::{CommandResult, SecretService},
};

#[derive(Debug, Deserialize, JsonSchema)]
struct RequestSecretsInput {
    /// Secrets to collect. Names must be valid environment variable names.
    fields: Vec<SecretField>,
    /// Non-sensitive explanation shown to the user. Never include credentials here.
    reason: String,
    /// Wait for submission in this tool call (true), or return immediately (false).
    wait: Option<bool>,
    /// Maximum wait in seconds, from 1 to 3600. The request stays pending after a timeout.
    timeout_seconds: Option<u64>,
    /// Open the system browser automatically in compatibility mode. Native URL elicitation always asks for client consent.
    open_browser: Option<bool>,
    /// Popup language: en, it or es. Overrides the server default for this request.
    language: Option<Language>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct WaitInput {
    request_id: String,
    timeout_seconds: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct RunInput {
    /// Stored names to inject as environment variables with the same names.
    names: Vec<String>,
    /// Approved executable to run directly, without a shell.
    program: String,
    /// Individual arguments to pass to the executable.
    args: Option<Vec<String>>,
    /// Optional working directory, relative to the configured project root.
    cwd: Option<PathBuf>,
    timeout_seconds: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct NamesResult {
    names: Vec<String>,
}

#[derive(Clone)]
pub struct PopupSecretsServer {
    service: SecretService,
    tool_router: ToolRouter<Self>,
}

impl PopupSecretsServer {
    pub fn new(service: SecretService) -> Self {
        Self {
            service,
            tool_router: Self::tool_router(),
        }
    }

    pub async fn serve_stdio(self) -> anyhow::Result<()> {
        let service = self.serve(stdio()).await.map_err(|error| {
            eprintln!("cannot start MCP server: {error}");
            anyhow::anyhow!(error.to_string())
        })?;
        service
            .waiting()
            .await
            .map_err(|error| anyhow::anyhow!(error.to_string()))?;
        Ok(())
    }

    fn notify_after_completion(&self, peer: Peer<RoleServer>, request_id: String) {
        let service = self.service.clone();
        tokio::spawn(async move {
            loop {
                let Ok(result) = service.wait(&request_id, Some(3_600)).await else {
                    return;
                };
                match result.status {
                    RequestStatus::Pending | RequestStatus::TimedOut => continue,
                    RequestStatus::Ready
                    | RequestStatus::Cancelled
                    | RequestStatus::Expired
                    | RequestStatus::Failed => {
                        send_legacy_completion_notification(peer, result).await;
                        return;
                    }
                }
            }
        });
    }

    async fn request_secrets_mrtr(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        if let Some(request_id) = request.request_state {
            let response = request
                .input_responses
                .as_ref()
                .and_then(|responses| responses.get("secrets"))
                .ok_or_else(|| {
                    McpError::invalid_params("missing URL elicitation response", None)
                })?;
            let response = ElicitResult::deserialize(response)
                .map_err(|_| McpError::invalid_params("invalid URL elicitation response", None))?;
            let input: RequestSecretsInput = serde_json::from_value(serde_json::Value::Object(
                request.arguments.unwrap_or_default(),
            ))
            .map_err(invalid_params)?;
            let mut result = match response.action {
                ElicitationAction::Accept if input.wait.unwrap_or(true) => self
                    .service
                    .wait(&request_id, input.timeout_seconds)
                    .await
                    .map_err(invalid_params)?,
                ElicitationAction::Accept => self
                    .service
                    .status(&request_id)
                    .await
                    .map_err(invalid_params)?,
                ElicitationAction::Decline | ElicitationAction::Cancel => self
                    .service
                    .cancel(&request_id)
                    .await
                    .map_err(invalid_params)?,
                _ => {
                    return Err(McpError::invalid_params(
                        "unsupported URL elicitation action",
                        None,
                    ));
                }
            };
            result.url = None;
            return structured_result(&result).map(CallToolResponse::from);
        }

        let input: RequestSecretsInput = serde_json::from_value(serde_json::Value::Object(
            request.arguments.unwrap_or_default(),
        ))
        .map_err(invalid_params)?;
        let reason = input.reason.clone();
        let request = self
            .service
            .request_localized(input.fields, input.reason, false, input.language)
            .await
            .map_err(invalid_params)?;
        let request_id = request.request_id.clone();
        let url = request
            .url
            .ok_or_else(|| McpError::internal_error("missing local elicitation URL", None))?;
        let mut input_requests = InputRequests::new();
        input_requests.insert(
            "secrets".into(),
            InputRequest::Elicitation(ElicitRequest::new(
                ElicitRequestParams::UrlElicitationParams {
                    meta: None,
                    message: reason,
                    url,
                    elicitation_id: String::new(),
                },
            )),
        );
        Ok(InputRequiredResult::new(Some(input_requests), Some(request_id)).into())
    }
}

#[tool_router(router = tool_router)]
impl PopupSecretsServer {
    #[tool(
        description = "Ask the user for one or more project secrets through a local browser popup. Values never enter MCP or the AI context. Uses native URL elicitation on MCP 2026 clients and a compatibility flow elsewhere. Use wait=false to continue other work; call wait_for_secrets to resume."
    )]
    async fn request_secrets(
        &self,
        context: RequestContext<RoleServer>,
        Parameters(input): Parameters<RequestSecretsInput>,
    ) -> Result<Json<RequestSnapshot>, McpError> {
        let wait = input.wait.unwrap_or(true);
        let request = self
            .service
            .request_localized(
                input.fields,
                input.reason,
                input.open_browser.unwrap_or(true),
                input.language,
            )
            .await
            .map_err(invalid_params)?;
        let request_id = request.request_id.clone();
        self.notify_after_completion(context.peer, request_id.clone());
        if wait {
            let result = self
                .service
                .wait(&request_id, input.timeout_seconds)
                .await
                .map_err(invalid_params)?;
            Ok(Json(result))
        } else {
            Ok(Json(request))
        }
    }

    #[tool(
        description = "Wait for a pending secret request or read its current status. A timeout does not cancel the popup. Never asks for or returns secret values."
    )]
    async fn wait_for_secrets(
        &self,
        Parameters(input): Parameters<WaitInput>,
    ) -> Result<Json<RequestSnapshot>, McpError> {
        let result = self
            .service
            .wait(&input.request_id, input.timeout_seconds)
            .await
            .map_err(invalid_params)?;
        Ok(Json(result))
    }

    #[tool(
        description = "List pending and completed popup requests. Returns only request IDs, statuses and secret names. Popup URLs are never included after automatic browser launch."
    )]
    async fn list_secret_requests(&self) -> Result<Json<Vec<RequestSnapshot>>, McpError> {
        let requests = self.service.list_requests().await;
        Ok(Json(requests))
    }

    #[tool(
        description = "List stored secret names only. There is deliberately no tool to read secret values."
    )]
    async fn list_secrets(&self) -> Result<Json<NamesResult>, McpError> {
        let names = self.service.store().names().map_err(internal_error)?;
        Ok(Json(NamesResult { names }))
    }

    #[tool(
        description = "Run an approved command with selected secrets injected as environment variables. Direct, base64 and URL-encoded occurrences are redacted from captured output. Does not invoke a shell. Programs must be approved explicitly with the CLI."
    )]
    async fn run_with_secrets(
        &self,
        Parameters(input): Parameters<RunInput>,
    ) -> Result<Json<CommandResult>, McpError> {
        let result = self
            .service
            .run(
                input.names,
                input.program,
                input.args.unwrap_or_default(),
                input.cwd,
                input.timeout_seconds,
            )
            .await
            .map_err(invalid_params)?;
        Ok(Json(result))
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for PopupSecretsServer {
    fn get_info(&self) -> ServerConfig {
        let mut config = ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::from_build_env())
            .with_instructions(
                "Use request_secrets whenever credentials are needed; never ask the user to paste credentials into chat or files manually. Native MCP 2026 URL elicitation is used when available. For asynchronous requests, continue other work and call wait_for_secrets when credentials are needed. run_with_secrets only executes programs approved by the user. Secret values must never be written into responses, logs, source files or documentation."
                    .to_string(),
            );
        config.protocol_version = ProtocolVersion::V_2026_07_28;
        config
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let native_elicitation = context
            .protocol_version()
            .as_ref()
            .is_some_and(|version| version.as_str() >= ProtocolVersion::V_2026_07_28.as_str())
            && context
                .client_capabilities()
                .and_then(|capabilities| capabilities.elicitation)
                .is_some_and(|elicitation| elicitation.url.is_some());
        if request.name == "request_secrets" && native_elicitation {
            return self.request_secrets_mrtr(request, context).await;
        }
        self.tool_router
            .call(ToolCallContext::new(self, request, context))
            .await
    }
}

fn structured_result<T: Serialize>(value: &T) -> Result<CallToolResult, McpError> {
    let value = serde_json::to_value(value).map_err(internal_error)?;
    Ok(CallToolResult::structured(value))
}

fn invalid_params(error: impl std::fmt::Display) -> McpError {
    McpError::new(ErrorCode::INVALID_PARAMS, error.to_string(), None)
}

fn internal_error(error: impl std::fmt::Display) -> McpError {
    McpError::new(ErrorCode::INTERNAL_ERROR, error.to_string(), None)
}

#[allow(deprecated)]
async fn send_legacy_completion_notification(peer: Peer<RoleServer>, result: RequestSnapshot) {
    let (event, message) = match result.status {
        RequestStatus::Ready => (
            "secrets_ready",
            "The requested project secrets are ready. Resume the pending task. Do not ask for or reveal their values.",
        ),
        RequestStatus::Cancelled => (
            "secrets_cancelled",
            "The user cancelled the secret request. Resume without those credentials or ask how to proceed.",
        ),
        _ => (
            "secrets_failed",
            "The local secret request failed. Resume with a safe fallback or report the failure.",
        ),
    };
    let data = json!({
        "event": event,
        "request_id": result.request_id,
        "names": result.names,
        "message": message
    });
    let _ = peer
        .notify_logging_message(LoggingMessageNotificationParam::new(
            LoggingLevel::Info,
            data,
        ))
        .await;
}
