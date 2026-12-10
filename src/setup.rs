use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::{Value, json};
use tempfile::NamedTempFile;

use crate::{model::Language, store::SecretStore};

const START: &str = "<!-- wol-popup-secrets-to-ai:start -->";
const END: &str = "<!-- wol-popup-secrets-to-ai:end -->";
const AGENTS_TEMPLATE: &str = include_str!("../AGENTS.template.md");
const SKILL_TEMPLATE: &str = include_str!("../.agents/skills/wol-popup-secrets-to-ai/SKILL.md");
const MCP_SERVER_ID: &str = "wol-popup-secrets";

#[derive(Debug)]
pub struct SetupOptions {
    pub language: Language,
    pub with_skill: bool,
    pub mcp_config: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
pub struct SetupReport {
    pub project: PathBuf,
    pub agents_updated: bool,
    pub skill_installed: bool,
    pub mcp_config: Option<PathBuf>,
    pub encrypted_store: bool,
}

#[derive(Debug, Serialize)]
pub struct DoctorCheck {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Serialize)]
pub struct DoctorReport {
    pub healthy: bool,
    pub checks: Vec<DoctorCheck>,
}

#[derive(Debug, Serialize)]
pub struct UninstallReport {
    pub agents_block_removed: bool,
    pub skill_removed: bool,
    pub mcp_config: Option<PathBuf>,
    pub secrets_deleted: bool,
    pub binary_removal_command: String,
}

pub fn setup(project: &Path, options: &SetupOptions) -> Result<SetupReport> {
    let store = SecretStore::new(project)?;
    store.init()?;
    let agents_updated = upsert_agents(project)?;
    let skill_installed = if options.with_skill {
        install_skill(project)?
    } else {
        false
    };
    let mcp_config = options
        .mcp_config
        .as_deref()
        .map(|path| configure_mcp(project, path, options.language))
        .transpose()?;
    Ok(SetupReport {
        project: store.project_root().to_path_buf(),
        agents_updated,
        skill_installed,
        mcp_config,
        encrypted_store: store.is_encrypted()?,
    })
}

pub fn doctor(project: &Path, mcp_config: Option<&Path>) -> DoctorReport {
    let mut checks = Vec::new();
    match SecretStore::new(project) {
        Ok(store) => {
            checks.push(check(
                "project_root",
                true,
                store.project_root().display().to_string(),
            ));
            checks.push(check(
                "gitignore",
                read_optional(&store.storage_dir().join(".gitignore")).contains('*')
                    && read_optional(&project.join(".gitignore"))
                        .contains("/.wol-popup-secrets-to-ai/"),
                ".wol-popup-secrets-to-ai has local and project ignore rules".into(),
            ));
            checks.push(match store.names() {
                Ok(names) => check(
                    "keyring_and_store",
                    true,
                    format!("keyring decrypts the store; {} secret name(s)", names.len()),
                ),
                Err(error) => check("keyring_and_store", false, error.to_string()),
            });
            checks.push(match store.is_encrypted() {
                Ok(encrypted) => check(
                    "encrypted_store",
                    encrypted,
                    if encrypted {
                        "ciphertext only".into()
                    } else {
                        "legacy plaintext; save a value to migrate".into()
                    },
                ),
                Err(error) => check("encrypted_store", false, error.to_string()),
            });
            checks.push(check(
                "allowed_programs",
                true,
                match store.allowed_programs() {
                    Ok(programs) if programs.is_empty() => "no commands approved".into(),
                    Ok(programs) => programs.join(", "),
                    Err(error) => error.to_string(),
                },
            ));
        }
        Err(error) => checks.push(check("project_root", false, error.to_string())),
    }
    checks.push(check(
        "agents_instructions",
        marked_block(&read_optional(&project.join("AGENTS.md"))).is_some(),
        "managed instruction block is present and complete".into(),
    ));
    checks.push(check(
        "skill",
        project
            .join(".agents/skills/wol-popup-secrets-to-ai/SKILL.md")
            .exists(),
        "project skill is installed (optional)".into(),
    ));
    if let Some(path) = mcp_config {
        let resolved = resolve_project_path(project, path);
        checks.push(check(
            "mcp_config",
            read_optional(&resolved).contains(MCP_SERVER_ID),
            resolved.display().to_string(),
        ));
    }
    let healthy = checks
        .iter()
        .filter(|check| {
            matches!(
                check.name.as_str(),
                "project_root"
                    | "gitignore"
                    | "keyring_and_store"
                    | "encrypted_store"
                    | "agents_instructions"
                    | "mcp_config"
            )
        })
        .all(|check| check.ok);
    DoctorReport { healthy, checks }
}

pub fn uninstall(
    project: &Path,
    mcp_config: Option<&Path>,
    delete_secrets: bool,
) -> Result<UninstallReport> {
    let agents_path = project.join("AGENTS.md");
    let agents_block_removed = remove_agents_block(&agents_path)?;
    let skill_path = project.join(".agents/skills/wol-popup-secrets-to-ai");
    let skill_removed = if skill_path.exists() {
        fs::remove_dir_all(skill_path)?;
        true
    } else {
        false
    };
    let mcp_config = mcp_config
        .map(|path| remove_mcp(project, path))
        .transpose()?;
    if delete_secrets {
        let store = SecretStore::new(project)?;
        if store.storage_dir().exists() {
            fs::remove_dir_all(store.storage_dir())?;
            crate::crypto::delete_master_key(store.project_root())?;
        }
    }
    Ok(UninstallReport {
        agents_block_removed,
        skill_removed,
        mcp_config,
        secrets_deleted: delete_secrets,
        binary_removal_command: "cargo uninstall wol-popup-secrets-to-ai".into(),
    })
}

fn upsert_agents(project: &Path) -> Result<bool> {
    let path = project.join("AGENTS.md");
    let existing = read_optional(&path);
    let updated = upsert_marked_block(&existing, AGENTS_TEMPLATE);
    if updated == existing {
        return Ok(false);
    }
    write_atomic(&path, updated.as_bytes())?;
    Ok(true)
}

fn install_skill(project: &Path) -> Result<bool> {
    let path = project.join(".agents/skills/wol-popup-secrets-to-ai/SKILL.md");
    let existing = read_optional(&path);
    if existing == SKILL_TEMPLATE {
        return Ok(false);
    }
    write_atomic(&path, SKILL_TEMPLATE.as_bytes())?;
    Ok(true)
}

fn configure_mcp(project: &Path, path: &Path, language: Language) -> Result<PathBuf> {
    let path = resolve_project_path(project, path);
    let existing = read_optional(&path);
    let mut root: Value = if existing.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(&existing).context("MCP config is not valid JSON")?
    };
    let object = root
        .as_object_mut()
        .context("MCP config root must be an object")?;
    let servers = object
        .entry("mcpServers")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .context("mcpServers must be an object")?;
    let executable = std::env::current_exe()?;
    servers.insert(
        MCP_SERVER_ID.into(),
        json!({
            "command": executable,
            "args": ["--language", language.as_str(), "mcp", "--project", project]
        }),
    );
    backup(&path)?;
    write_atomic(
        &path,
        format!("{}\n", serde_json::to_string_pretty(&root)?).as_bytes(),
    )?;
    Ok(path)
}

fn remove_mcp(project: &Path, path: &Path) -> Result<PathBuf> {
    let path = resolve_project_path(project, path);
    let existing = read_optional(&path);
    if existing.trim().is_empty() {
        return Ok(path);
    }
    let mut root: Value = serde_json::from_str(&existing)?;
    if let Some(servers) = root
        .as_object_mut()
        .and_then(|object| object.get_mut("mcpServers"))
        .and_then(Value::as_object_mut)
    {
        servers.remove(MCP_SERVER_ID);
    }
    backup(&path)?;
    write_atomic(
        &path,
        format!("{}\n", serde_json::to_string_pretty(&root)?).as_bytes(),
    )?;
    Ok(path)
}

fn remove_agents_block(path: &Path) -> Result<bool> {
    let existing = read_optional(path);
    let Some((start, end)) = marked_block_bounds(&existing) else {
        return Ok(false);
    };
    let updated = format!("{}{}", &existing[..start], &existing[end..]);
    write_atomic(path, updated.as_bytes())?;
    Ok(true)
}

fn upsert_marked_block(existing: &str, template: &str) -> String {
    if marked_block(existing).map(str::trim_end) == Some(template.trim_end()) {
        return existing.to_string();
    }
    if let Some((start, end)) = marked_block_bounds(existing) {
        return format!("{}{}{}", &existing[..start], template, &existing[end..]);
    }
    if existing.trim().is_empty() {
        return template.to_string();
    }
    if let Some(start) = existing.find("## Project secrets with wol-popup-secrets-to-ai") {
        return format!("{}{}", &existing[..start], template);
    }
    format!("{}\n\n{}", existing.trim_end(), template)
}

fn marked_block(content: &str) -> Option<&str> {
    let (start, end) = marked_block_bounds(content)?;
    Some(&content[start..end])
}

fn marked_block_bounds(content: &str) -> Option<(usize, usize)> {
    let start = content.find(START)?;
    let end = content[start..].find(END)? + start + END.len();
    Some((start, end))
}

fn check(name: &str, ok: bool, detail: String) -> DoctorCheck {
    DoctorCheck {
        name: name.into(),
        ok,
        detail,
    }
}

fn read_optional(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

fn resolve_project_path(project: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        project.join(path)
    }
}

fn backup(path: &Path) -> Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let backup = path.with_extension(format!("bak.{timestamp}"));
    fs::copy(path, backup)?;
    Ok(())
}

fn write_atomic(path: &Path, content: &[u8]) -> Result<()> {
    let parent = path.parent().context("path has no parent")?;
    fs::create_dir_all(parent)?;
    let mut temporary = NamedTempFile::new_in(parent)?;
    std::io::Write::write_all(temporary.as_file_mut(), content)?;
    temporary
        .persist(path)
        .map_err(|error| error.error)
        .with_context(|| format!("cannot write {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_updates_are_idempotent_and_preserve_other_instructions() {
        let original = format!("Before\n{AGENTS_TEMPLATE}\nAfter\n");
        let once = upsert_marked_block(&original, AGENTS_TEMPLATE);
        let twice = upsert_marked_block(&once, AGENTS_TEMPLATE);
        assert_eq!(once, twice);
        assert!(twice.starts_with("Before"));
        assert!(twice.ends_with("After\n"));
        assert_eq!(twice.matches(START).count(), 1);
    }

    #[test]
    fn complete_lifecycle_preserves_project_and_mcp_neighbors() {
        let temporary = tempfile::tempdir().unwrap();
        let project = temporary.path();
        fs::write(project.join("AGENTS.md"), "Custom rules\n").unwrap();
        fs::write(project.join("other.json"), "{}").unwrap();
        let mcp = project.join("mcp.json");
        fs::write(&mcp, r#"{"mcpServers":{"other":{"command":"other"}}}"#).unwrap();
        let options = SetupOptions {
            language: Language::It,
            with_skill: true,
            mcp_config: Some(mcp.clone()),
        };
        setup(project, &options).unwrap();
        setup(project, &options).unwrap();
        assert!(
            fs::read_to_string(project.join("AGENTS.md"))
                .unwrap()
                .contains("Custom rules")
        );
        assert!(fs::read_to_string(&mcp).unwrap().contains("other"));
        assert!(doctor(project, Some(&mcp)).healthy);
        uninstall(project, Some(&mcp), false).unwrap();
        assert!(
            fs::read_to_string(project.join("AGENTS.md"))
                .unwrap()
                .contains("Custom rules")
        );
        assert!(!fs::read_to_string(&mcp).unwrap().contains(MCP_SERVER_ID));
    }
}
