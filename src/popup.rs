use std::{collections::BTreeMap, sync::Arc, time::Duration};

use anyhow::{Context, Result, bail};
use axum::{
    Router,
    body::Body,
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, Request, StatusCode, header},
    middleware::{self, Next},
    response::Response,
    routing::get,
};
use tokio::{net::TcpListener, sync::watch};
use zeroize::{Zeroize, Zeroizing};

use crate::{
    model::{Language, RequestStatus, SecretField, validate_name, validate_secret_value},
    store::SecretStore,
};

const MAX_FORM_BYTES: usize = 2_200_000;
const MAX_ENV_BYTES: u64 = 1_048_576;
const POPUP_LIFETIME: Duration = Duration::from_secs(900);

#[derive(Clone)]
struct PopupState {
    token: String,
    fields: Arc<Vec<SecretField>>,
    reason: String,
    store: SecretStore,
    status: watch::Sender<RequestStatus>,
    expected_host: String,
    expected_origin: String,
    language: Language,
}

pub struct PopupHandle {
    pub id: String,
    pub url: String,
    pub status: watch::Sender<RequestStatus>,
}

pub async fn spawn(
    store: SecretStore,
    fields: Vec<SecretField>,
    reason: String,
    language: Language,
) -> Result<PopupHandle> {
    spawn_with_lifetime(store, fields, reason, language, POPUP_LIFETIME).await
}

async fn spawn_with_lifetime(
    store: SecretStore,
    fields: Vec<SecretField>,
    reason: String,
    language: Language,
    lifetime: Duration,
) -> Result<PopupHandle> {
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .context("cannot bind the local secret popup")?;
    let address = listener.local_addr()?;
    let id = uuid::Uuid::new_v4().to_string();
    let token = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let url = format!("http://{address}/request/{token}");
    let (status, _) = watch::channel(RequestStatus::Pending);
    let state = PopupState {
        token,
        fields: Arc::new(fields),
        reason,
        store,
        status: status.clone(),
        expected_host: address.to_string(),
        expected_origin: format!("http://{address}"),
        language,
    };

    let router = Router::new()
        .route("/request/{token}", get(show_form).post(submit_form))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            validate_request,
        ))
        .layer(DefaultBodyLimit::max(MAX_FORM_BYTES))
        .with_state(state);

    let task_status = status.clone();
    tokio::spawn(async move {
        if let Err(error) = axum::serve(listener, router).await {
            eprintln!("local secret popup stopped unexpectedly: {error}");
            task_status.send_replace(RequestStatus::Failed);
        }
    });
    let expiry_status = status.clone();
    tokio::spawn(async move {
        tokio::time::sleep(lifetime).await;
        expiry_status.send_replace(RequestStatus::Expired);
    });

    Ok(PopupHandle { id, url, status })
}

async fn validate_request(
    State(state): State<PopupState>,
    request: Request<Body>,
    next: Next,
) -> Result<Response, StatusCode> {
    if *state.status.borrow() != RequestStatus::Pending {
        return Ok(page_response(
            StatusCode::GONE,
            render_expired(
                state.language.resolve(
                    request
                        .headers()
                        .get(header::ACCEPT_LANGUAGE)
                        .and_then(|value| value.to_str().ok()),
                ),
            ),
        ));
    }
    let headers = request.headers();
    if headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        != Some(state.expected_host.as_str())
    {
        return Err(StatusCode::FORBIDDEN);
    }
    if request.method() == axum::http::Method::POST {
        if headers
            .get("sec-fetch-site")
            .and_then(|value| value.to_str().ok())
            == Some("cross-site")
        {
            return Err(StatusCode::FORBIDDEN);
        }
        if let Some(origin) = headers.get(header::ORIGIN) {
            let valid = match origin.to_str().ok() {
                Some("null") => true,
                None => false,
                Some(value) => {
                    url::Url::parse(value)
                        .ok()
                        .map(|url| url.origin().ascii_serialization())
                        .as_deref()
                        == Some(state.expected_origin.as_str())
                }
            };
            if !valid {
                return Err(StatusCode::FORBIDDEN);
            }
        }
    }
    Ok(next.run(request).await)
}

async fn show_form(
    State(state): State<PopupState>,
    Path(token): Path<String>,
    headers: HeaderMap,
) -> Result<Response, StatusCode> {
    if token != state.token {
        return Err(StatusCode::NOT_FOUND);
    }
    let names = state
        .store
        .names()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let language = accepted_language(&state, &headers);
    Ok(page_response(
        StatusCode::OK,
        render_form(&state, &names, None, language),
    ))
}

struct Submission(BTreeMap<String, String>);

impl Drop for Submission {
    fn drop(&mut self) {
        for value in self.0.values_mut() {
            value.zeroize();
        }
    }
}

async fn submit_form(
    State(state): State<PopupState>,
    Path(token): Path<String>,
    headers: HeaderMap,
    form: Result<axum::Form<BTreeMap<String, String>>, axum::extract::rejection::FormRejection>,
) -> Result<Response, StatusCode> {
    if token != state.token {
        return Err(StatusCode::NOT_FOUND);
    }
    if headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_none_or(|value| !value.starts_with("application/x-www-form-urlencoded"))
    {
        return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let language = accepted_language(&state, &headers);
    let text = translations(language);
    let mut submission = Submission(form.map_err(|_| StatusCode::BAD_REQUEST)?.0);
    let action = submission.0.remove("action").unwrap_or_default();
    if action == "cancel" {
        finish(&state, RequestStatus::Cancelled).await;
        return Ok(page_response(
            StatusCode::OK,
            render_finished(language, false),
        ));
    }
    if action == "import_env" {
        return import_env(&state, &mut submission, language).await;
    }

    let existing = state
        .store
        .names()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if replaces_existing(&state, &existing, &submission.0)
        && submission
            .0
            .get("overwrite_confirmation")
            .map(String::as_str)
            != Some("yes")
    {
        return Ok(page_response(
            StatusCode::UNPROCESSABLE_ENTITY,
            render_form(&state, &existing, Some(text.overwrite_error), language),
        ));
    }
    let missing: Vec<String> = state
        .fields
        .iter()
        .filter(|field| field.is_required() && !existing.contains(&field.name))
        .filter(|field| {
            submission
                .0
                .get(&field.name)
                .is_none_or(|value| value.is_empty())
        })
        .map(|field| field.name.clone())
        .collect();
    if !missing.is_empty() {
        let message = format!("{}{}.", text.missing_values, missing.join(", "));
        return Ok(page_response(
            StatusCode::UNPROCESSABLE_ENTITY,
            render_form(&state, &existing, Some(&message), language),
        ));
    }

    let requested: BTreeMap<String, String> = state
        .fields
        .iter()
        .filter_map(|field| {
            submission
                .0
                .remove(&field.name)
                .map(|value| (field.name.clone(), value))
        })
        .collect();
    state
        .store
        .save_many(requested)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    finish(&state, RequestStatus::Ready).await;
    Ok(page_response(
        StatusCode::OK,
        render_finished(language, true),
    ))
}

async fn import_env(
    state: &PopupState,
    submission: &mut Submission,
    language: Language,
) -> Result<Response, StatusCode> {
    let text = translations(language);
    let path = submission.0.remove("env_path").unwrap_or_default();
    let existing = state
        .store
        .names()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let result = (|| -> Result<(BTreeMap<String, String>, usize)> {
        let values = read_env_file(std::path::Path::new(&path))?;
        let replacements = values.keys().filter(|name| existing.contains(name)).count();
        Ok((values, replacements))
    })();
    let (values, replacements) = match result {
        Ok(result) => result,
        Err(_) => {
            return Ok(page_response(
                StatusCode::UNPROCESSABLE_ENTITY,
                render_form(state, &existing, Some(text.env_error), language),
            ));
        }
    };
    if replacements > 0
        && submission
            .0
            .get("overwrite_confirmation")
            .map(String::as_str)
            != Some("yes")
    {
        return Ok(page_response(
            StatusCode::UNPROCESSABLE_ENTITY,
            render_form(state, &existing, Some(text.overwrite_error), language),
        ));
    }
    state
        .store
        .save_many(values)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let missing = required_missing(state).await?;
    if !missing.is_empty() {
        let message = format!("{}{}.", text.missing_values, missing.join(", "));
        return Ok(page_response(
            StatusCode::UNPROCESSABLE_ENTITY,
            render_form(state, &existing, Some(&message), language),
        ));
    }
    finish(state, RequestStatus::Ready).await;
    Ok(page_response(
        StatusCode::OK,
        render_finished(language, true),
    ))
}

async fn required_missing(state: &PopupState) -> Result<Vec<String>, StatusCode> {
    let existing = state
        .store
        .names()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(state
        .fields
        .iter()
        .filter(|field| field.is_required() && !existing.contains(&field.name))
        .map(|field| field.name.clone())
        .collect())
}

fn replaces_existing(
    state: &PopupState,
    existing: &[String],
    submission: &BTreeMap<String, String>,
) -> bool {
    state.fields.iter().any(|field| {
        existing.contains(&field.name)
            && submission
                .get(&field.name)
                .is_some_and(|value| !value.is_empty())
    })
}

fn accepted_language(state: &PopupState, headers: &HeaderMap) -> Language {
    state.language.resolve(
        headers
            .get(header::ACCEPT_LANGUAGE)
            .and_then(|value| value.to_str().ok()),
    )
}

async fn finish(state: &PopupState, status: RequestStatus) {
    state.status.send_replace(status);
}

fn page_response(status: StatusCode, body: String) -> Response {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::REFERRER_POLICY, "no-referrer")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
        )
        .body(Body::from(body))
        .expect("static response headers are valid")
}

struct Translations {
    eyebrow: &'static str,
    asked: &'static str,
    why: &'static str,
    already: &'static str,
    optional: &'static str,
    missing_values: &'static str,
    save: &'static str,
    cancel: &'static str,
    show: &'static str,
    hide: &'static str,
    overwrite_label: &'static str,
    overwrite_error: &'static str,
    import_label: &'static str,
    import_button: &'static str,
    env_error: &'static str,
    privacy_before: &'static str,
    privacy_after: &'static str,
    saved_title: &'static str,
    saved_message: &'static str,
    cancelled_title: &'static str,
    cancelled_message: &'static str,
    expired_title: &'static str,
    expired_message: &'static str,
    final_privacy: &'static str,
    page_title: &'static str,
}

fn translations(language: Language) -> Translations {
    match language {
        Language::It => Translations {
            eyebrow: "RICHIESTA LOCALE DI SECRET DEL PROGETTO",
            asked: "L'agente di codifica ha richiesto i seguenti secret.",
            why: "Motivo",
            already: "Già salvato. Lascia vuoto per mantenere il valore attuale.",
            optional: "facoltativo",
            missing_values: "Inserisci un valore per: ",
            save: "Salva secret",
            cancel: "Annulla",
            show: "Mostra",
            hide: "Nascondi",
            overwrite_label: "Confermo la sostituzione dei valori esistenti non vuoti",
            overwrite_error: "Conferma esplicitamente la sostituzione dei valori esistenti.",
            import_label: "Percorso locale di un file .env da importare",
            import_button: "Importa .env",
            env_error: "Impossibile importare il file .env. Controlla percorso, dimensione e formato.",
            privacy_before: "I valori vengono inviati solo a 127.0.0.1 e salvati cifrati in",
            privacy_after: ". Non vengono restituiti all'agente.",
            saved_title: "Secret salvati",
            saved_message: "Puoi chiudere questa scheda e tornare all'agente di codifica.",
            cancelled_title: "Richiesta annullata",
            cancelled_message: "Non sono state inviate modifiche. Puoi chiudere questa scheda.",
            expired_title: "Richiesta scaduta",
            expired_message: "Questa richiesta non è più attiva. Torna all'agente e avviane una nuova.",
            final_privacy: "L'agente riceve solo lo stato della richiesta, mai i valori inseriti.",
            page_title: "Secret del progetto",
        },
        Language::Es => Translations {
            eyebrow: "SOLICITUD LOCAL DE SECRETOS DEL PROYECTO",
            asked: "El agente de codificación ha solicitado los siguientes secretos.",
            why: "Motivo",
            already: "Ya guardado. Déjalo vacío para conservar el valor actual.",
            optional: "opcional",
            missing_values: "Introduce un valor para: ",
            save: "Guardar secretos",
            cancel: "Cancelar",
            show: "Mostrar",
            hide: "Ocultar",
            overwrite_label: "Confirmo el reemplazo de los valores existentes no vacíos",
            overwrite_error: "Confirma explícitamente el reemplazo de los valores existentes.",
            import_label: "Ruta local de un archivo .env para importar",
            import_button: "Importar .env",
            env_error: "No se puede importar el archivo .env. Comprueba la ruta, el tamaño y el formato.",
            privacy_before: "Los valores se envían solo a 127.0.0.1 y se guardan cifrados en",
            privacy_after: ". No se devuelven al agente.",
            saved_title: "Secretos guardados",
            saved_message: "Puedes cerrar esta pestaña y volver al agente de codificación.",
            cancelled_title: "Solicitud cancelada",
            cancelled_message: "No se han enviado cambios. Puedes cerrar esta pestaña.",
            expired_title: "Solicitud caducada",
            expired_message: "Esta solicitud ya no está activa. Vuelve al agente e inicia una nueva.",
            final_privacy: "El agente recibe solo el estado de la solicitud, nunca los valores introducidos.",
            page_title: "Secretos del proyecto",
        },
        _ => Translations {
            eyebrow: "LOCAL PROJECT SECRET REQUEST",
            asked: "The coding agent asked for the following secret(s).",
            why: "Why",
            already: "Already stored. Leave blank to keep the current value.",
            optional: "optional",
            missing_values: "Enter a value for: ",
            save: "Save secrets",
            cancel: "Cancel",
            show: "Show",
            hide: "Hide",
            overwrite_label: "I confirm replacing non-empty existing values",
            overwrite_error: "Explicitly confirm replacement of existing values.",
            import_label: "Local path of a .env file to import",
            import_button: "Import .env",
            env_error: "Cannot import the .env file. Check its path, size and format.",
            privacy_before: "Values go only to 127.0.0.1 and are stored encrypted in",
            privacy_after: ". They are not returned to the agent.",
            saved_title: "Secrets saved",
            saved_message: "You can close this tab and return to the coding agent.",
            cancelled_title: "Request cancelled",
            cancelled_message: "No changes were submitted. You can close this tab.",
            expired_title: "Request expired",
            expired_message: "This request is no longer active. Return to the agent and start a new one.",
            final_privacy: "The agent receives only the request status, never the submitted values.",
            page_title: "Project secrets",
        },
    }
}

fn render_form(
    state: &PopupState,
    existing: &[String],
    error: Option<&str>,
    language: Language,
) -> String {
    let text = translations(language);
    let fields = state
        .fields
        .iter()
        .map(|field| {
            let name = escape_html(&field.name);
            let description = field
                .description
                .as_deref()
                .map(escape_html)
                .unwrap_or_default();
            let exists = existing.contains(&field.name);
            let required = if field.is_required() && !exists { " required" } else { "" };
            let hint = if exists {
                format!("<small>{}</small>", text.already)
            } else {
                String::new()
            };
            let optional = if field.is_required() {
                String::new()
            } else {
                format!(" <small>({})</small>", text.optional)
            };
            let input = if field.is_multiline() {
                format!("<textarea id=\"{name}\" class=\"secret-multiline\" name=\"{name}\" maxlength=\"65536\" autocomplete=\"off\" spellcheck=\"false\" rows=\"6\"{required}></textarea>")
            } else {
                format!("<input id=\"{name}\" name=\"{name}\" type=\"password\" maxlength=\"65536\" autocomplete=\"off\" spellcheck=\"false\"{required}>")
            };
            format!(
                "<label for=\"{name}\"><code>{name}</code>{optional}</label>{hint}<p class=\"description\">{description}</p><div class=\"secret-input\">{input}<button class=\"toggle\" type=\"button\" data-show=\"{}\" data-hide=\"{}\" onclick=\"toggleSecret('{name}',this)\">{}</button></div>",
                text.show, text.hide, text.show
            )
        })
        .collect::<String>();
    let error = error
        .map(|message| {
            format!(
                "<p class=\"error\" role=\"alert\">{}</p>",
                escape_html(message)
            )
        })
        .unwrap_or_default();
    let overwrite = if existing.is_empty() {
        String::new()
    } else {
        format!(
            "<label class=\"overwrite\"><input type=\"checkbox\" name=\"overwrite_confirmation\" value=\"yes\"> {}</label>",
            text.overwrite_label
        )
    };

    layout(
        language,
        text.page_title,
        &format!(
            "<main><p class=\"eyebrow\">{}</p><h1>wol-popup-secrets-to-ai</h1><p>{}</p><section><strong>{}</strong><p>{}</p></section>{error}<form method=\"post\" autocomplete=\"off\">{fields}{overwrite}<div class=\"actions\"><button type=\"submit\" name=\"action\" value=\"save\">{}</button><button class=\"secondary\" type=\"submit\" name=\"action\" value=\"cancel\" formnovalidate>{}</button></div><hr><label for=\"env_path\">{}</label><input id=\"env_path\" name=\"env_path\" type=\"text\" placeholder=\".env\" autocomplete=\"off\"><div class=\"actions\"><button class=\"secondary\" type=\"submit\" name=\"action\" value=\"import_env\" formnovalidate>{}</button></div></form><p class=\"privacy\">{} <code>.wol-popup-secrets-to-ai/</code>{}</p></main>",
            text.eyebrow,
            text.asked,
            text.why,
            escape_html(&state.reason),
            text.save,
            text.cancel,
            text.import_label,
            text.import_button,
            text.privacy_before,
            text.privacy_after,
        ),
    )
}

fn render_finished(language: Language, saved: bool) -> String {
    let text = translations(language);
    let (title, message) = if saved {
        (text.saved_title, text.saved_message)
    } else {
        (text.cancelled_title, text.cancelled_message)
    };
    layout(
        language,
        text.page_title,
        &format!(
            "<main><h1>{title}</h1><p>{message}</p><p class=\"privacy\">{}</p></main>",
            text.final_privacy
        ),
    )
}

fn render_expired(language: Language) -> String {
    let text = translations(language);
    layout(
        language,
        text.page_title,
        &format!(
            "<main><h1>{}</h1><p>{}</p><p class=\"privacy\">{}</p></main>",
            text.expired_title, text.expired_message, text.final_privacy
        ),
    )
}

fn layout(language: Language, title: &str, content: &str) -> String {
    format!(
        "<!doctype html><html lang=\"{}\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><meta name=\"referrer\" content=\"no-referrer\"><title>{title}</title><style>color-scheme:dark;*{{box-sizing:border-box}}body{{margin:0;background:#0c111b;color:#e8edf7;font:16px/1.55 system-ui,sans-serif;display:grid;place-items:center;min-height:100vh;padding:24px}}main{{width:min(100%,680px);background:#151d2b;border:1px solid #2b3950;border-radius:18px;padding:32px;box-shadow:0 24px 80px #0008}}h1{{margin:0 0 12px;font-size:28px}}label{{display:block;font-weight:700;margin-top:24px}}section{{background:#0c111b;border-left:3px solid #8b7cff;padding:8px 16px;margin:20px 0}}input,textarea{{width:100%;margin-top:8px;background:#0c111b;color:#fff;border:1px solid #43516a;border-radius:9px;padding:12px;font:16px monospace}}input:focus,textarea:focus{{outline:2px solid #8b7cff}}textarea{{resize:vertical}}.secret-multiline{{-webkit-text-security:disc}}.secret-multiline.revealed{{-webkit-text-security:none}}.secret-input{{position:relative}}.secret-input input,.secret-input textarea{{padding-right:100px}}button{{border:0;border-radius:9px;background:#8b7cff;color:#0c111b;font-weight:750;padding:12px 18px;cursor:pointer}}button.secondary{{background:transparent;color:#c5cede;border:1px solid #43516a}}button.toggle{{position:absolute;right:8px;top:15px;background:transparent;color:#a99fff;padding:6px;font-size:13px}}.actions{{display:flex;gap:12px;margin-top:28px}}.description,small,.privacy{{color:#a9b5c9}}small{{display:block;margin-top:4px}}.privacy{{font-size:13px;margin-top:24px}}.error{{color:#ffb4ab;font-weight:700}}.eyebrow{{color:#a99fff;font-size:12px;letter-spacing:.12em}}.overwrite{{font-size:14px;color:#ffcf8b}}.overwrite input{{width:auto;margin-right:8px}}hr{{border:0;border-top:1px solid #2b3950;margin:28px 0}}code{{overflow-wrap:anywhere}}</style><script>function toggleSecret(id,button){{const field=document.getElementById(id);if(field.tagName==='TEXTAREA'){{field.classList.toggle('revealed');const hidden=!field.classList.contains('revealed');button.textContent=hidden?button.dataset.show:button.dataset.hide;}}else{{const hidden=field.type==='password';field.type=hidden?'text':'password';button.textContent=hidden?button.dataset.hide:button.dataset.show;}}}}</script></head><body>{content}</body></html>",
        language.resolve(None).as_str()
    )
}

fn read_env_file(path: &std::path::Path) -> Result<BTreeMap<String, String>> {
    let metadata = std::fs::metadata(path).context("cannot inspect .env")?;
    if !metadata.is_file() || metadata.len() > MAX_ENV_BYTES {
        bail!(".env is not a regular file or is too large");
    }
    let content = Zeroizing::new(std::fs::read_to_string(path).context("cannot read .env")?);
    parse_env(&content)
}

fn parse_env(content: &str) -> Result<BTreeMap<String, String>> {
    let mut values = BTreeMap::new();
    for (index, line) in content.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let (name, value) = line
            .split_once('=')
            .with_context(|| format!("invalid .env entry at line {}", index + 1))?;
        let name = name.trim();
        validate_name(name)?;
        let mut value = value.trim().to_string();
        if value.starts_with('"') && value.ends_with('"') && value.len() >= 2 {
            value = value[1..value.len() - 1]
                .replace("\\n", "\n")
                .replace("\\r", "\r")
                .replace("\\t", "\t")
                .replace("\\\"", "\"")
                .replace("\\\\", "\\");
        } else if value.starts_with('\'') && value.ends_with('\'') && value.len() >= 2 {
            value = value[1..value.len() - 1].to_string();
        }
        validate_secret_value(&value)?;
        if !value.is_empty() {
            values.insert(name.to_string(), value);
        }
        if values.len() > 32 {
            bail!(".env contains too many secrets");
        }
    }
    if values.is_empty() {
        bail!(".env contains no usable secrets");
    }
    Ok(values)
}

fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multiline_env_values_without_returning_them() {
        let values = parse_env("export API_KEY=abc\nCERT=\"line1\\nline2\"\n# comment").unwrap();
        assert_eq!(values["CERT"], "line1\nline2");
        assert_eq!(values["API_KEY"], "abc");
    }

    #[test]
    fn browser_language_falls_back_to_english() {
        assert_eq!(Language::Auto.resolve(Some("it-IT,it;q=0.9")), Language::It);
        assert_eq!(Language::Auto.resolve(Some("es-MX")), Language::Es);
        assert_eq!(Language::Auto.resolve(Some("fr-FR")), Language::En);
    }

    #[tokio::test]
    async fn pending_popup_expires_with_a_readable_page() {
        let temporary = tempfile::tempdir().unwrap();
        let store = SecretStore::new(temporary.path()).unwrap();
        let handle = spawn_with_lifetime(
            store,
            vec![SecretField::new("TOKEN", None)],
            "Expiry test".into(),
            Language::En,
            Duration::from_millis(20),
        )
        .await
        .unwrap();
        let receiver = handle.status.subscribe();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(*receiver.borrow(), RequestStatus::Expired);
        let response = reqwest::get(handle.url).await.unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::GONE);
        assert!(response.text().await.unwrap().contains("Request expired"));
    }
}
