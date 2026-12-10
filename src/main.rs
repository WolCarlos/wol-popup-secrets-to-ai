use std::{path::PathBuf, process::ExitCode};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use wol_popup_secrets_to_ai::{
    SecretField, SecretService, SecretStore,
    mcp::PopupSecretsServer,
    model::Language,
    setup::{self, SetupOptions},
};

#[derive(Parser)]
#[command(
    name = "wol-popup-secrets-to-ai",
    version,
    about = "Collect secrets outside the AI context and inject them into commands"
)]
struct Cli {
    /// Language used by the secret popup: en, it or es.
    #[arg(long, global = true, value_enum, default_value_t = Language::Auto)]
    language: Language,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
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
    /// Configure AGENTS.md, the skill and optionally an MCP config.
    Setup {
        #[arg(long, default_value = ".")]
        project: PathBuf,
        #[arg(long)]
        with_skill: bool,
        #[arg(long, num_args = 0..=1, default_missing_value = ".mcp.json")]
        with_mcp: Option<PathBuf>,
    },
    /// Update managed project instructions, skill and MCP configuration.
    Update {
        #[arg(long, default_value = ".")]
        project: PathBuf,
        #[arg(long)]
        with_skill: bool,
        #[arg(long, num_args = 0..=1, default_missing_value = ".mcp.json")]
        with_mcp: Option<PathBuf>,
    },
    /// Verify installation, encryption, Git exclusions and agent integrations.
    Doctor {
        #[arg(long, default_value = ".")]
        project: PathBuf,
        #[arg(long)]
        mcp_config: Option<PathBuf>,
    },
    /// Remove agent integrations; preserve secrets unless explicitly requested.
    Uninstall {
        #[arg(long, default_value = ".")]
        project: PathBuf,
        #[arg(long)]
        mcp_config: Option<PathBuf>,
        #[arg(long)]
        delete_secrets: bool,
    },
    /// Open a local popup and wait until all requested secrets are saved.
    Request {
        #[arg(long, default_value = ".")]
        project: PathBuf,
        #[arg(long = "name", required = true)]
        names: Vec<String>,
        /// Optional secret names; missing values do not block completion.
        #[arg(long = "optional-name")]
        optional_names: Vec<String>,
        /// Optional multiline secret names, suitable for certificates and PEM keys.
        #[arg(long = "multiline-name")]
        multiline_names: Vec<String>,
        #[arg(long)]
        reason: String,
        #[arg(long, default_value_t = 600)]
        timeout_seconds: u64,
        #[arg(long)]
        no_open: bool,
    },
    /// Approve a bare executable name for secret injection.
    ApproveCommand {
        #[arg(long, default_value = ".")]
        project: PathBuf,
        #[arg(long)]
        program: String,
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
        Commands::Mcp { project } => {
            let service = SecretService::new(project)?.with_language(language);
            PopupSecretsServer::new(service).serve_stdio().await?;
        }
        Commands::Init { project } => {
            let store = SecretStore::new(project)?;
            store.init()?;
            print_json(&serde_json::json!({
                "initialized": true,
                "directory": store.storage_dir().file_name().unwrap().to_string_lossy(),
                "gitignored": true
            }))?;
        }
        Commands::Setup {
            project,
            with_skill,
            with_mcp,
        }
        | Commands::Update {
            project,
            with_skill,
            with_mcp,
        } => {
            let options = SetupOptions {
                language,
                with_skill,
                mcp_config: with_mcp,
            };
            print_json(&setup::setup(&project, &options)?)?;
        }
        Commands::Doctor {
            project,
            mcp_config,
        } => {
            let report = setup::doctor(&project, mcp_config.as_deref());
            print_json(&report)?;
            if !report.healthy {
                return Ok(ExitCode::FAILURE);
            }
        }
        Commands::Uninstall {
            project,
            mcp_config,
            delete_secrets,
        } => {
            print_json(&setup::uninstall(
                &project,
                mcp_config.as_deref(),
                delete_secrets,
            )?)?;
        }
        Commands::Request {
            project,
            names,
            optional_names,
            multiline_names,
            reason,
            timeout_seconds,
            no_open,
        } => {
            let service = SecretService::new(project)?.with_language(language);
            let mut fields: Vec<SecretField> = names
                .into_iter()
                .map(|name| SecretField::new(name, None))
                .collect();
            fields.extend(optional_names.into_iter().map(|name| SecretField {
                name,
                description: None,
                required: Some(false),
                multiline: Some(false),
            }));
            fields.extend(multiline_names.into_iter().map(|name| SecretField {
                name,
                description: None,
                required: Some(false),
                multiline: Some(true),
            }));
            let request = service.request(fields, reason, !no_open).await?;
            if no_open {
                eprintln!("{}", serde_json::to_string(&request)?);
            }
            let result = service
                .wait(&request.request_id, Some(timeout_seconds))
                .await?;
            if result.status == wol_popup_secrets_to_ai::RequestStatus::Ready {
                tokio::time::sleep(std::time::Duration::from_millis(750)).await;
            }
            print_json(&result)?;
            if result.status != wol_popup_secrets_to_ai::RequestStatus::Ready {
                return Ok(ExitCode::FAILURE);
            }
        }
        Commands::ApproveCommand { project, program } => {
            let store = SecretStore::new(project)?;
            store.approve_program(&program)?;
            print_json(&serde_json::json!({ "approved": program.to_ascii_lowercase() }))?;
        }
        Commands::List { project } => {
            let store = SecretStore::new(project)?;
            print_json(&serde_json::json!({ "names": store.names()? }))?;
        }
        Commands::Remove { project, name } => {
            let store = SecretStore::new(project)?;
            print_json(&serde_json::json!({ "removed": store.remove(&name)?, "name": name }))?;
        }
        Commands::Run {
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
