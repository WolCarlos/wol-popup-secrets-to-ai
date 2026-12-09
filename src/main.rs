use std::{path::PathBuf, process::ExitCode};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use wol_popup_secrets_to_ai::{
    SecretField, SecretService, SecretStore, mcp::PopupSecretsServer, model::Language,
};

#[derive(Parser)]
#[command(
    name = "wol-popup-secrets-to-ai",
    version,
    about = "Collect secrets outside the AI context and inject them into commands"
)]
struct Cli {
    /// Language used by the secret popup: en, it or es.
    #[arg(long, global = true, value_enum, default_value_t = Language::En)]
    language: Language,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Start the MCP server on standard input/output.
    Mcp {
        #[arg(long, default_value = ".")]
        project: PathBuf,
    },
    /// Create the private project directory and Git exclusions.
    Init {
        #[arg(long, default_value = ".")]
        project: PathBuf,
    },
    /// Open a local popup and wait until all requested secrets are saved.
    Request {
        #[arg(long, default_value = ".")]
        project: PathBuf,
        #[arg(long = "name", required = true)]
        names: Vec<String>,
        #[arg(long)]
        reason: String,
        #[arg(long, default_value_t = 600)]
        timeout_seconds: u64,
        #[arg(long)]
        no_open: bool,
    },
    /// List stored names without reading values into the output.
    List {
        #[arg(long, default_value = ".")]
        project: PathBuf,
    },
    /// Remove a stored secret by name.
    Remove {
        #[arg(long, default_value = ".")]
        project: PathBuf,
        #[arg(long)]
        name: String,
    },
    /// Run a command with selected secrets in its environment.
    Run {
        #[arg(long, default_value = ".")]
        project: PathBuf,
        #[arg(long = "name", required = true)]
        names: Vec<String>,
        #[arg(long, default_value_t = 600)]
        timeout_seconds: u64,
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
}

#[tokio::main]
async fn main() -> ExitCode {
    match execute(Cli::parse()).await {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn execute(cli: Cli) -> Result<ExitCode> {
    let language = cli.language;
    match cli.command {
        Command::Mcp { project } => {
            let service = SecretService::new(project)?.with_language(language);
            PopupSecretsServer::new(service).serve_stdio().await?;
        }
        Command::Init { project } => {
            let store = SecretStore::new(project)?;
            store.init()?;
            print_json(&serde_json::json!({
                "initialized": true,
                "directory": store.storage_dir().file_name().unwrap().to_string_lossy(),
                "gitignored": true
            }))?;
        }
        Command::Request {
            project,
            names,
            reason,
            timeout_seconds,
            no_open,
        } => {
            let service = SecretService::new(project)?.with_language(language);
            let fields = names
                .into_iter()
                .map(|name| SecretField::new(name, None))
                .collect();
            let request = service.request(fields, reason, !no_open).await?;
            let result = service
                .wait(&request.request_id, Some(timeout_seconds))
                .await?;
            print_json(&result)?;
            if result.status != wol_popup_secrets_to_ai::RequestStatus::Ready {
                return Ok(ExitCode::FAILURE);
            }
        }
        Command::List { project } => {
            let store = SecretStore::new(project)?;
            print_json(&serde_json::json!({ "names": store.names()? }))?;
        }
        Command::Remove { project, name } => {
            let store = SecretStore::new(project)?;
            print_json(&serde_json::json!({ "removed": store.remove(&name)?, "name": name }))?;
        }
        Command::Run {
            project,
            names,
            timeout_seconds,
            command,
        } => {
            let Some((program, args)) = command.split_first() else {
                bail!("a command is required after --");
            };
            let service = SecretService::new(project)?;
            let result = service
                .run(
                    names,
                    program.clone(),
                    args.to_vec(),
                    None,
                    Some(timeout_seconds),
                )
                .await
                .context("command failed")?;
            print!("{}", result.stdout);
            eprint!("{}", result.stderr);
            if !result.success {
                return Ok(result
                    .exit_code
                    .and_then(|code| u8::try_from(code).ok())
                    .map(ExitCode::from)
                    .unwrap_or(ExitCode::FAILURE));
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn print_json(value: &impl serde::Serialize) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}
