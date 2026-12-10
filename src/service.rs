use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
};

use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::{
    process::Command,
    sync::{Mutex, watch},
    time::timeout,
};

use crate::{
    model::{
        Language, RequestSnapshot, RequestStatus, SecretField, timeout_duration, validate_fields,
        validate_name, validate_reason,
    },
    popup,
    store::SecretStore,
};

#[derive(Clone)]
struct RequestEntry {
    names: Vec<String>,
    url: String,
    expose_url: bool,
    status: watch::Sender<RequestStatus>,
}

#[derive(Clone)]
pub struct SecretService {
    store: SecretStore,
    requests: Arc<Mutex<HashMap<String, RequestEntry>>>,
    language: Language,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
pub struct CommandResult {
    pub success: bool,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl SecretService {
    pub fn new(project_root: impl AsRef<Path>) -> Result<Self> {
        let store = SecretStore::new(project_root)?;
        store.init()?;
        Ok(Self {
            store,
            requests: Arc::new(Mutex::new(HashMap::new())),
            language: Language::default(),
        })
    }

    pub fn with_language(mut self, language: Language) -> Self {
        self.language = language;
        self
    }

    pub fn store(&self) -> &SecretStore {
        &self.store
    }

    pub async fn request(
        &self,
        fields: Vec<SecretField>,
        reason: String,
        open_browser: bool,
    ) -> Result<RequestSnapshot> {
        self.request_localized(fields, reason, open_browser, None)
            .await
    }

    pub async fn request_localized(
        &self,
        fields: Vec<SecretField>,
        reason: String,
        open_browser: bool,
        language: Option<Language>,
    ) -> Result<RequestSnapshot> {
        validate_fields(&fields)?;
        validate_reason(&reason)?;
        let names: Vec<String> = fields.iter().map(|field| field.name.clone()).collect();
        let popup = popup::spawn(
            self.store.clone(),
            fields,
            reason,
            language.unwrap_or(self.language),
        )
        .await?;
        let request_id = popup.id.clone();
        let snapshot = RequestSnapshot {
            request_id: request_id.clone(),
            status: RequestStatus::Pending,
            names: names.clone(),
            url: (!open_browser).then_some(popup.url.clone()),
            timed_out: false,
        };
        self.requests.lock().await.insert(
            request_id,
            RequestEntry {
                names,
                url: popup.url.clone(),
                expose_url: !open_browser,
                status: popup.status,
            },
        );
        if open_browser && let Err(error) = open::that_detached(&popup.url) {
            eprintln!("could not open the browser automatically: {error}");
        }
        Ok(snapshot)
    }

    pub async fn wait(
        &self,
        request_id: &str,
        timeout_seconds: Option<u64>,
    ) -> Result<RequestSnapshot> {
        let duration = timeout_duration(timeout_seconds)?;
        let entry = self
            .requests
            .lock()
            .await
            .get(request_id)
            .cloned()
            .with_context(|| format!("unknown request_id {request_id}"))?;
        let mut receiver = entry.status.subscribe();
        let initial = *receiver.borrow_and_update();
        if initial != RequestStatus::Pending {
            return Ok(snapshot(request_id, &entry, initial, false));
        }

        match timeout(duration, receiver.changed()).await {
            Ok(Ok(())) => {
                let status = *receiver.borrow_and_update();
                Ok(snapshot(request_id, &entry, status, false))
            }
            Ok(Err(_)) => Ok(snapshot(request_id, &entry, RequestStatus::Failed, false)),
            Err(_) => Ok(snapshot(request_id, &entry, RequestStatus::TimedOut, true)),
        }
    }

    pub async fn status(&self, request_id: &str) -> Result<RequestSnapshot> {
        let entry = self
            .requests
            .lock()
            .await
            .get(request_id)
            .cloned()
            .with_context(|| format!("unknown request_id {request_id}"))?;
        let status = *entry.status.borrow();
        Ok(snapshot(request_id, &entry, status, false))
    }

    pub async fn cancel(&self, request_id: &str) -> Result<RequestSnapshot> {
        let entry = self
            .requests
            .lock()
            .await
            .get(request_id)
            .cloned()
            .with_context(|| format!("unknown request_id {request_id}"))?;
        entry.status.send_replace(RequestStatus::Cancelled);
        Ok(snapshot(
            request_id,
            &entry,
            RequestStatus::Cancelled,
            false,
        ))
    }

    pub async fn list_requests(&self) -> Vec<RequestSnapshot> {
        self.requests
            .lock()
            .await
            .iter()
            .map(|(id, entry)| snapshot(id, entry, *entry.status.borrow(), false))
            .collect()
    }

    pub async fn run(
        &self,
        names: Vec<String>,
        program: String,
        args: Vec<String>,
        cwd: Option<PathBuf>,
        timeout_seconds: Option<u64>,
    ) -> Result<CommandResult> {
        if names.is_empty() {
            bail!("at least one secret name is required");
        }
        if program.trim().is_empty() {
            bail!("program cannot be empty");
        }
        if !self.store.is_program_allowed(&program)? {
            bail!(
                "program {program:?} is not approved; ask the user to run `wol-popup-secrets-to-ai approve-command --project <PROJECT> --program {program}`"
            );
        }
        for name in &names {
            validate_name(name)?;
        }
        let values = self.store.values_for(&names)?;
        let all_values = self.store.all_values()?;
        let duration = timeout_duration(timeout_seconds)?;
        let working_directory = self.resolve_working_directory(cwd)?;

        let mut command = Command::new(&program);
        command
            .args(args)
            .current_dir(working_directory)
            .envs(&values)
            .stdin(Stdio::null())
            .kill_on_drop(true);
        let output = timeout(duration, command.output())
            .await
            .context("command timed out")??;

        let stdout = redact_bytes(&output.stdout, &all_values);
        let stderr = redact_bytes(&output.stderr, &all_values);
        Ok(CommandResult {
            success: output.status.success(),
            exit_code: output.status.code(),
            stdout: truncate_output(stdout),
            stderr: truncate_output(stderr),
        })
    }

    fn resolve_working_directory(&self, cwd: Option<PathBuf>) -> Result<PathBuf> {
        let Some(cwd) = cwd else {
            return Ok(self.store.project_root().to_path_buf());
        };
        if cwd.is_absolute() {
            bail!("cwd must be relative to the project root");
        }
        let candidate = self.store.project_root().join(cwd);
        let canonical = candidate.canonicalize().context("cannot resolve cwd")?;
        if !canonical.starts_with(self.store.project_root()) || !canonical.is_dir() {
            bail!("cwd must be an existing directory inside the project root");
        }
        Ok(canonical)
    }
}

fn snapshot(
    request_id: &str,
    entry: &RequestEntry,
    status: RequestStatus,
    timed_out: bool,
) -> RequestSnapshot {
    RequestSnapshot {
        request_id: request_id.to_owned(),
        status,
        names: entry.names.clone(),
        url: (entry.expose_url && status == RequestStatus::Pending).then(|| entry.url.clone()),
        timed_out,
    }
}

fn redact_bytes(bytes: &[u8], secrets: &BTreeMap<String, String>) -> String {
    let mut output = String::from_utf8_lossy(bytes).into_owned();
    let mut values: Vec<&str> = secrets.values().map(String::as_str).collect();
    values.sort_unstable_by_key(|value| std::cmp::Reverse(value.len()));
    for value in values {
        if !value.is_empty() {
            output = output.replace(value, "[REDACTED]");
            let encoded = base64::Engine::encode(
                &base64::engine::general_purpose::STANDARD,
                value.as_bytes(),
            );
            output = output.replace(&encoded, "[REDACTED]");
            let url_encoded =
                url::form_urlencoded::byte_serialize(value.as_bytes()).collect::<String>();
            output = output.replace(&url_encoded, "[REDACTED]");
        }
    }
    output
}

fn truncate_output(mut output: String) -> String {
    const MAX_OUTPUT_BYTES: usize = 512 * 1024;
    if output.len() <= MAX_OUTPUT_BYTES {
        return output;
    }
    let mut boundary = MAX_OUTPUT_BYTES;
    while !output.is_char_boundary(boundary) {
        boundary -= 1;
    }
    output.truncate(boundary);
    output.push_str("\n[output truncated]");
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_every_direct_occurrence() {
        let secrets = BTreeMap::from([
            ("A".into(), "short".into()),
            ("B".into(), "a-longer-secret".into()),
        ]);
        let output = redact_bytes(b"short a-longer-secret short", &secrets);
        assert_eq!(output, "[REDACTED] [REDACTED] [REDACTED]");
    }

    #[tokio::test]
    async fn run_injects_without_leaking_to_returned_output() {
        let temporary = tempfile::tempdir().unwrap();
        let service = SecretService::new(temporary.path()).unwrap();
        service
            .store
            .save_many(BTreeMap::from([("TOKEN".into(), "private-value".into())]))
            .unwrap();
        #[cfg(windows)]
        service.store.approve_program("cmd").unwrap();
        #[cfg(not(windows))]
        service.store.approve_program("sh").unwrap();

        #[cfg(windows)]
        let result = service
            .run(
                vec!["TOKEN".into()],
                "cmd".into(),
                vec!["/c".into(), "echo %TOKEN%".into()],
                None,
                Some(10),
            )
            .await
            .unwrap();
        #[cfg(not(windows))]
        let result = service
            .run(
                vec!["TOKEN".into()],
                "sh".into(),
                vec!["-c".into(), "printf %s \"$TOKEN\"".into()],
                None,
                Some(10),
            )
            .await
            .unwrap();
        assert!(result.success);
        assert!(!result.stdout.contains("private-value"));
        assert!(result.stdout.contains("[REDACTED]"));
    }
}
