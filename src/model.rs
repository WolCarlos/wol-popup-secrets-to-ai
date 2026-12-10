use std::time::Duration;

use anyhow::{Result, bail};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const DEFAULT_TIMEOUT_SECONDS: u64 = 600;
pub const MAX_TIMEOUT_SECONDS: u64 = 3_600;
const MAX_FIELDS: usize = 32;
const MAX_REASON_CHARS: usize = 1_000;
const MAX_DESCRIPTION_CHARS: usize = 500;
const MAX_SECRET_BYTES: usize = 65_536;

#[derive(
    Clone, Copy, Debug, Default, Deserialize, Serialize, JsonSchema, clap::ValueEnum, PartialEq, Eq,
)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    Auto,
    En,
    It,
    Es,
}

impl Language {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::En => "en",
            Self::It => "it",
            Self::Es => "es",
        }
    }

    pub fn resolve(self, accept_language: Option<&str>) -> Self {
        if self != Self::Auto {
            return self;
        }
        let language = accept_language.unwrap_or_default().to_ascii_lowercase();
        if language.starts_with("it") || language.contains(",it") || language.contains(";it") {
            Self::It
        } else if language.starts_with("es") || language.contains(",es") || language.contains(";es")
        {
            Self::Es
        } else {
            Self::En
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
pub struct SecretField {
    /// Environment-variable-style name, for example OPENAI_API_KEY.
    pub name: String,
    /// Non-sensitive explanation shown to the user in the local popup.
    pub description: Option<String>,
    /// Whether a value is required for new secrets. Defaults to true.
    pub required: Option<bool>,
    /// Render a multiline field for certificates and keys. Defaults to false.
    pub multiline: Option<bool>,
}

impl SecretField {
    pub fn new(name: impl Into<String>, description: Option<String>) -> Self {
        Self {
            name: name.into(),
            description,
            required: None,
            multiline: None,
        }
    }

    pub fn is_required(&self) -> bool {
        self.required.unwrap_or(true)
    }

    pub fn is_multiline(&self) -> bool {
        self.multiline.unwrap_or(false)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RequestStatus {
    Pending,
    Ready,
    Cancelled,
    Expired,
    Failed,
    TimedOut,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
pub struct RequestSnapshot {
    pub request_id: String,
    pub status: RequestStatus,
    pub names: Vec<String>,
    /// Loopback URL containing no secret values.
    pub url: Option<String>,
    pub timed_out: bool,
}

pub fn validate_fields(fields: &[SecretField]) -> Result<()> {
    if fields.is_empty() {
        bail!("at least one secret name is required");
    }
    if fields.len() > MAX_FIELDS {
        bail!("a request can contain at most {MAX_FIELDS} secrets");
    }

    let mut names = std::collections::HashSet::new();
    for field in fields {
        validate_name(&field.name)?;
        if !names.insert(field.name.to_ascii_uppercase()) {
            bail!("duplicate secret name: {}", field.name);
        }
        if field
            .description
            .as_deref()
            .is_some_and(|value| value.chars().count() > MAX_DESCRIPTION_CHARS)
        {
            bail!("description for {} is too long", field.name);
        }
    }
    Ok(())
}

pub fn validate_name(name: &str) -> Result<()> {
    let mut chars = name.chars();
    let valid_first = chars
        .next()
        .is_some_and(|c| c == '_' || c.is_ascii_alphabetic());
    if !valid_first || !chars.all(|c| c == '_' || c.is_ascii_alphanumeric()) || name.len() > 128 {
        bail!(
            "invalid secret name {name:?}; use an environment-variable name such as OPENAI_API_KEY"
        );
    }
    Ok(())
}

pub fn validate_reason(reason: &str) -> Result<()> {
    if reason.trim().is_empty() {
        bail!("a non-sensitive reason is required");
    }
    if reason.chars().count() > MAX_REASON_CHARS {
        bail!("the reason is too long");
    }
    Ok(())
}

pub fn validate_secret_value(value: &str) -> Result<()> {
    if value.len() > MAX_SECRET_BYTES {
        bail!("a secret exceeds the 64 KiB size limit");
    }
    if value.contains('\0') {
        bail!("secrets cannot contain NUL bytes");
    }
    Ok(())
}

pub fn timeout_duration(seconds: Option<u64>) -> Result<Duration> {
    let seconds = seconds.unwrap_or(DEFAULT_TIMEOUT_SECONDS);
    if seconds == 0 || seconds > MAX_TIMEOUT_SECONDS {
        bail!("timeout_seconds must be between 1 and {MAX_TIMEOUT_SECONDS}");
    }
    Ok(Duration::from_secs(seconds))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_environment_variable_names() {
        for name in ["API_KEY", "_PRIVATE", "Token2"] {
            validate_name(name).unwrap();
        }
    }

    #[test]
    fn rejects_ambiguous_or_invalid_names() {
        for name in ["", "2TOKEN", "A-B", "A.B", "../SECRET", "A B"] {
            assert!(validate_name(name).is_err(), "accepted {name}");
        }
    }

    #[test]
    fn rejects_duplicate_names_case_insensitively() {
        let fields = vec![
            SecretField::new("TOKEN", None),
            SecretField::new("token", None),
        ];
        assert!(validate_fields(&fields).is_err());
    }
}
