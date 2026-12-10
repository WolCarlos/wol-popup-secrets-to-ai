use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;
use zeroize::Zeroize;

use crate::{
    crypto,
    model::{validate_name, validate_secret_value},
};

pub const STORAGE_DIRECTORY: &str = ".wol-popup-secrets-to-ai";
const SECRETS_FILE: &str = "secrets.json";
const LOCK_FILE: &str = ".lock";
const CONFIG_FILE: &str = "config.json";

#[derive(Debug, Default, Deserialize, Serialize)]
struct StoreConfig {
    #[serde(default)]
    allowed_programs: BTreeSet<String>,
}

#[derive(Default, Deserialize, Serialize)]
struct SecretFile {
    #[serde(default)]
    secrets: BTreeMap<String, String>,
}

impl Drop for SecretFile {
    fn drop(&mut self) {
        for value in self.secrets.values_mut() {
            value.zeroize();
        }
    }
}

#[derive(Clone, Debug)]
pub struct SecretStore {
    project_root: PathBuf,
}

impl SecretStore {
    pub fn new(project_root: impl AsRef<Path>) -> Result<Self> {
        let project_root = project_root.as_ref();
        let project_root = if project_root.exists() {
            fs::canonicalize(project_root).with_context(|| {
                format!("cannot resolve project root {}", project_root.display())
            })?
        } else {
            bail!("project root does not exist: {}", project_root.display());
        };
        if !project_root.is_dir() {
            bail!(
                "project root is not a directory: {}",
                project_root.display()
            );
        }
        Ok(Self { project_root })
    }

    pub fn project_root(&self) -> &Path {
        &self.project_root
    }

    pub fn storage_dir(&self) -> PathBuf {
        self.project_root.join(STORAGE_DIRECTORY)
    }

    pub fn init(&self) -> Result<()> {
        let directory = self.storage_dir();
        fs::create_dir_all(&directory)
            .with_context(|| format!("cannot create {}", directory.display()))?;
        set_private_directory_permissions(&directory)?;

        let nested_ignore = directory.join(".gitignore");
        if !nested_ignore.exists() {
            fs::write(&nested_ignore, "*\n!.gitignore\n")?;
        }

        let root_ignore = self.project_root.join(".gitignore");
        let marker = "/.wol-popup-secrets-to-ai/";
        let existing = match fs::read_to_string(&root_ignore) {
            Ok(content) => content,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error.into()),
        };
        if !existing.lines().any(|line| line.trim() == marker) {
            let mut file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(root_ignore)?;
            if !existing.is_empty() && !existing.ends_with('\n') {
                writeln!(file)?;
            }
            writeln!(file, "{marker}")?;
        }
        Ok(())
    }

    pub fn names(&self) -> Result<Vec<String>> {
        self.init()?;
        let _guard = StorageLock::shared(&self.storage_dir())?;
        Ok(self.load_unlocked()?.secrets.keys().cloned().collect())
    }

    pub fn save_many(&self, updates: BTreeMap<String, String>) -> Result<Vec<String>> {
        self.init()?;
        let _guard = StorageLock::exclusive(&self.storage_dir())?;
        let mut file = self.load_unlocked()?;
        let mut changed = Vec::new();
        for (name, value) in updates {
            validate_name(&name)?;
            validate_secret_value(&value)?;
            if value.is_empty() {
                continue;
            }
            file.secrets.insert(name.clone(), value);
            changed.push(name);
        }
        self.write_unlocked(&file)?;
        Ok(changed)
    }

    pub fn remove(&self, name: &str) -> Result<bool> {
        validate_name(name)?;
        self.init()?;
        let _guard = StorageLock::exclusive(&self.storage_dir())?;
        let mut file = self.load_unlocked()?;
        let removed = file.secrets.remove(name).is_some();
        if removed {
            self.write_unlocked(&file)?;
        }
        Ok(removed)
    }

    pub fn values_for(&self, names: &[String]) -> Result<BTreeMap<String, String>> {
        self.init()?;
        let _guard = StorageLock::shared(&self.storage_dir())?;
        let file = self.load_unlocked()?;
        let mut values = BTreeMap::new();
        for name in names {
            validate_name(name)?;
            let value = file
                .secrets
                .get(name)
                .with_context(|| format!("secret {name} is not stored"))?;
            values.insert(name.clone(), value.clone());
        }
        Ok(values)
    }

    pub fn all_values(&self) -> Result<BTreeMap<String, String>> {
        self.init()?;
        let _guard = StorageLock::shared(&self.storage_dir())?;
        Ok(self.load_unlocked()?.secrets.clone())
    }

    pub fn allowed_programs(&self) -> Result<Vec<String>> {
        self.init()?;
        let _guard = StorageLock::shared(&self.storage_dir())?;
        Ok(self
            .load_config_unlocked()?
            .allowed_programs
            .into_iter()
            .collect())
    }

    pub fn approve_program(&self, program: &str) -> Result<()> {
        let program = normalize_program(program)?;
        self.init()?;
        let _guard = StorageLock::exclusive(&self.storage_dir())?;
        let mut config = self.load_config_unlocked()?;
        config.allowed_programs.insert(program);
        self.write_config_unlocked(&config)
    }

    pub fn is_program_allowed(&self, program: &str) -> Result<bool> {
        let program = normalize_program(program)?;
        self.init()?;
        let _guard = StorageLock::shared(&self.storage_dir())?;
        Ok(self
            .load_config_unlocked()?
            .allowed_programs
            .contains(&program))
    }

    pub fn is_encrypted(&self) -> Result<bool> {
        let path = self.secrets_path();
        match fs::read(&path) {
            Ok(bytes) => {
                let value: serde_json::Value = serde_json::from_slice(&bytes)?;
                Ok(value.get("ciphertext").is_some())
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
            Err(error) => Err(error.into()),
        }
    }

    fn load_config_unlocked(&self) -> Result<StoreConfig> {
        match fs::read(self.storage_dir().join(CONFIG_FILE)) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(StoreConfig::default())
            }
            Err(error) => Err(error.into()),
        }
    }

    fn write_config_unlocked(&self, config: &StoreConfig) -> Result<()> {
        let mut temporary = NamedTempFile::new_in(self.storage_dir())?;
        serde_json::to_writer(temporary.as_file_mut(), config)?;
        temporary.as_file_mut().flush()?;
        temporary
            .persist(self.storage_dir().join(CONFIG_FILE))
            .map_err(|error| error.error)?;
        Ok(())
    }

    fn secrets_path(&self) -> PathBuf {
        self.storage_dir().join(SECRETS_FILE)
    }

    fn load_unlocked(&self) -> Result<SecretFile> {
        let path = self.secrets_path();
        match fs::read(&path) {
            Ok(mut bytes) => {
                let plaintext = crypto::decrypt(&self.project_root, &bytes)?;
                let file = if let Some(mut plaintext) = plaintext {
                    let file = serde_json::from_slice(&plaintext)
                        .context("cannot decode decrypted secrets")?;
                    plaintext.zeroize();
                    file
                } else {
                    serde_json::from_slice(&bytes).context("cannot decode legacy secrets")?
                };
                bytes.zeroize();
                Ok(file)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(SecretFile::default()),
            Err(error) => Err(error).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    fn write_unlocked(&self, file: &SecretFile) -> Result<()> {
        let directory = self.storage_dir();
        let mut plaintext = serde_json::to_vec(file)?;
        let encrypted = crypto::encrypt(&self.project_root, &mut plaintext)?;
        let mut temporary = NamedTempFile::new_in(&directory)?;
        set_private_file_permissions(temporary.as_file())?;
        serde_json::to_writer(temporary.as_file_mut(), &encrypted)?;
        temporary.as_file_mut().flush()?;
        temporary.as_file().sync_all()?;
        let destination = self.secrets_path();
        temporary
            .persist(&destination)
            .map_err(|error| error.error)
            .with_context(|| format!("cannot replace {}", destination.display()))?;
        set_private_file_permissions(&File::open(destination)?)?;
        Ok(())
    }
}

fn normalize_program(program: &str) -> Result<String> {
    let program = program.trim();
    if program.is_empty()
        || program.len() > 128
        || program.contains('/')
        || program.contains('\\')
        || program.contains("..")
    {
        bail!("program must be a bare executable name without a path");
    }
    Ok(program.to_ascii_lowercase())
}

struct StorageLock {
    file: File,
}

impl StorageLock {
    fn shared(directory: &Path) -> Result<Self> {
        let file = lock_file(directory)?;
        FileExt::lock_shared(&file).context("cannot lock secret store")?;
        Ok(Self { file })
    }

    fn exclusive(directory: &Path) -> Result<Self> {
        let file = lock_file(directory)?;
        FileExt::lock_exclusive(&file).context("cannot lock secret store")?;
        Ok(Self { file })
    }
}

impl Drop for StorageLock {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.file);
    }
}

fn lock_file(directory: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(directory.join(LOCK_FILE))?;
    set_private_file_permissions(&file)?;
    Ok(file)
}

#[cfg(unix)]
fn set_private_file_permissions(file: &File) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(not(unix))]
fn set_private_file_permissions(_file: &File) -> Result<()> {
    Ok(())
}

#[cfg(unix)]
fn set_private_directory_permissions(directory: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(directory, fs::Permissions::from_mode(0o700))?;
    Ok(())
}

#[cfg(windows)]
fn set_private_directory_permissions(directory: &Path) -> Result<()> {
    let username = std::env::var("USERNAME").context("cannot determine the Windows user")?;
    let domain = std::env::var("USERDOMAIN").unwrap_or_else(|_| ".".into());
    let grant = format!(r"{domain}\{username}:(OI)(CI)F");
    let status = std::process::Command::new("icacls")
        .arg(directory)
        .arg("/inheritance:r")
        .arg("/grant:r")
        .arg(grant)
        .output()
        .context("cannot apply Windows ACLs to the private directory")?;
    if !status.status.success() {
        bail!("Windows refused the private directory ACLs");
    }
    Ok(())
}

#[cfg(all(not(unix), not(windows)))]
fn set_private_directory_permissions(_directory: &Path) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_names_without_exposing_values_in_the_api() {
        let temporary = tempfile::tempdir().unwrap();
        let store = SecretStore::new(temporary.path()).unwrap();
        let values = BTreeMap::from([("API_TOKEN".into(), "not-a-real-token".into())]);
        assert_eq!(store.save_many(values).unwrap(), vec!["API_TOKEN"]);
        assert_eq!(store.names().unwrap(), vec!["API_TOKEN"]);
        assert!(
            fs::read_to_string(temporary.path().join(".gitignore"))
                .unwrap()
                .contains("/.wol-popup-secrets-to-ai/")
        );
    }

    #[test]
    fn files_contain_only_ciphertext_and_legacy_files_migrate() {
        let temporary = tempfile::tempdir().unwrap();
        let store = SecretStore::new(temporary.path()).unwrap();
        store.init().unwrap();
        let path = store.storage_dir().join(SECRETS_FILE);
        fs::write(&path, r#"{"secrets":{"TOKEN":"legacy-fake"}}"#).unwrap();
        assert!(!store.is_encrypted().unwrap());
        store
            .save_many(BTreeMap::from([("NEW_TOKEN".into(), "new-fake".into())]))
            .unwrap();
        let stored = fs::read_to_string(path).unwrap();
        assert!(stored.contains("ciphertext"));
        assert!(!stored.contains("legacy-fake"));
        assert!(!stored.contains("new-fake"));
        assert_eq!(
            store.values_for(&["TOKEN".into()]).unwrap()["TOKEN"],
            "legacy-fake"
        );
        assert!(store.is_encrypted().unwrap());
    }

    #[test]
    fn blank_updates_do_not_replace_existing_values() {
        let temporary = tempfile::tempdir().unwrap();
        let store = SecretStore::new(temporary.path()).unwrap();
        store
            .save_many(BTreeMap::from([("TOKEN".into(), "first".into())]))
            .unwrap();
        store
            .save_many(BTreeMap::from([("TOKEN".into(), String::new())]))
            .unwrap();
        assert_eq!(
            store.values_for(&["TOKEN".into()]).unwrap()["TOKEN"],
            "first"
        );
    }
}
