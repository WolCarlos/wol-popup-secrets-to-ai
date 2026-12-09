use std::path::PathBuf;

use rmcp::{
    ErrorData as McpError, ServerHandler, ServiceExt,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::*,
    schemars::JsonSchema,
    service::{Peer, RequestContext, RoleServer},
    tool, tool_handler, tool_router,
    transport::stdio,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    model::{Language, RequestSnapshot, SecretField},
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
    /// Open the system browser automatically. The loopback URL is returned either way.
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
    /// Executable to run directly, without a shell.
    program: String,
    /// Individual arguments to pass to the executable.
    args: Option<Vec<String>>,
    /// Optional working directory, relative to the configured project root.
    cwd: Option<PathBuf>,
    timeout_seconds: Option<u64>,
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
                    crate::model::RequestStatus::Pending
                    | crate::model::RequestStatus::TimedOut => continue,
                    crate::model::RequestStatus::Ready
                    | crate::model::RequestStatus::Cancelled
                    | crate::model::RequestStatus::Failed => {
                        send_completion_notification(peer, result).await;
                        return;
                    }
                }
            }
        });
    }
}

#[tool_router(router = tool_router)]
impl PopupSecretsServer {
    #[tool(
        description = "Ask the user for one or more project secrets through a local browser popup. Values never enter MCP or the AI context. Use wait=false to continue other work; call wait_for_secrets to resume. Returns metadata and a loopback URL only."
    )]
    async fn request_secrets(
        &self,
        context: RequestContext<RoleServer>,
        Parameters(input): Parameters<RequestSecretsInput>,
    ) -> Result<CallToolResult, McpError> {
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
                .map_err(internal_error)?;
            json_result(&result)
        } else {
            json_result(&request)
        }
    }

    #[tool(
        description = "Wait for a pending secret request or read its current status. A timeout does not cancel the popup. Never asks for or returns secret values."
    )]
    async fn wait_for_secrets(
        &self,
        Parameters(input): Parameters<WaitInput>,
    ) -> Result<CallToolResult, McpError> {
        let result = self
            .service
            .wait(&input.request_id, input.timeout_seconds)
            .await
            .map_err(invalid_params)?;
        json_result(&result)
    }

    #[tool(
        description = "List pending and completed popup requests. Returns only request IDs, statuses, names and loopback URLs."
    )]
    async fn list_secret_requests(&self) -> Result<CallToolResult, McpError> {
        let requests = self.service.list_requests().await;
        json_result(&requests)
    }

    #[tool(
        description = "List stored secret names only. There is deliberately no tool to read secret values."
    )]
    async fn list_secrets(&self) -> Result<CallToolResult, McpError> {
        let names = self.service.store().names().map_err(internal_error)?;
        json_result(&json!({ "names": names }))
    }

    #[tool(
        description = "Run a trusted command with selected secrets injected as environment variables. Direct occurrences of stored values are redacted from captured stdout/stderr. Does not invoke a shell. Use only commands that need the credentials."
    )]
    async fn run_with_secrets(
        &self,
        Parameters(input): Parameters<RunInput>,
    ) -> Result<CallToolResult, McpError> {
        let result: CommandResult = self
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
        json_result(&result)
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for PopupSecretsServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::from_build_env())
            .with_instructions(
                "Use request_secrets whenever credentials are needed; never ask the user to paste credentials into chat. The popup stores values in the project without returning them. For asynchronous requests, continue other work and use wait_for_secrets after a secrets_ready notification or when the task needs the credentials. run_with_secrets injects stored values without revealing them directly. Secret values must never be written into responses, logs, source files or documentation."
                    .to_string(),
            )
    }
}

fn json_result<T: Serialize>(value: &T) -> Result<CallToolResult, McpError> {
    let text = serde_json::to_string_pretty(value).map_err(internal_error)?;
    Ok(CallToolResult::success(vec![ContentBlock::text(text)]))
}

fn invalid_params(error: impl std::fmt::Display) -> McpError {
    McpError::new(ErrorCode::INVALID_PARAMS, error.to_string(), None)
}

fn internal_error(error: impl std::fmt::Display) -> McpError {
    McpError::new(ErrorCode::INTERNAL_ERROR, error.to_string(), None)
}

#[allow(deprecated)]
async fn send_completion_notification(peer: Peer<RoleServer>, result: RequestSnapshot) {
    let (event, message) = match result.status {
        crate::model::RequestStatus::Ready => (
            "secrets_ready",
            "The requested project secrets are ready. Resume the pending task. Do not ask for or reveal their values.",
        ),
        crate::model::RequestStatus::Cancelled => (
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
