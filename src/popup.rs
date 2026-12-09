use std::{collections::BTreeMap, sync::Arc};

use anyhow::{Context, Result};
use axum::{
    Router,
    body::Body,
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, Request, StatusCode, header},
    middleware::{self, Next},
    response::Response,
    routing::get,
};
use tokio::{
    net::TcpListener,
    sync::{Mutex, oneshot, watch},
};
use zeroize::Zeroize;

use crate::{
    model::{RequestStatus, SecretField},
    store::SecretStore,
};

const MAX_FORM_BYTES: usize = 2_200_000;

#[derive(Clone)]
struct PopupState {
    token: String,
    fields: Arc<Vec<SecretField>>,
    reason: String,
    store: SecretStore,
    status: watch::Sender<RequestStatus>,
    shutdown: Arc<Mutex<Option<oneshot::Sender<()>>>>,
    expected_host: String,
    expected_origin: String,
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
    let (shutdown, shutdown_receiver) = oneshot::channel();
    let state = PopupState {
        token,
        fields: Arc::new(fields),
        reason,
        store,
        status: status.clone(),
        shutdown: Arc::new(Mutex::new(Some(shutdown))),
        expected_host: address.to_string(),
        expected_origin: format!("http://{address}"),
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
        let server = axum::serve(listener, router).with_graceful_shutdown(async {
            let _ = shutdown_receiver.await;
        });
        if let Err(error) = server.await {
            eprintln!("local secret popup stopped unexpectedly: {error}");
            task_status.send_replace(RequestStatus::Failed);
        }
    });

    Ok(PopupHandle { id, url, status })
}

async fn validate_request(
    State(state): State<PopupState>,
    request: Request<Body>,
    next: Next,
) -> Result<Response, StatusCode> {
    let headers = request.headers();
    if headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        != Some(state.expected_host.as_str())
    {
        return Err(StatusCode::FORBIDDEN);
    }
    if request.method() == axum::http::Method::POST
        && let Some(origin) = headers.get(header::ORIGIN)
        && origin.to_str().ok() != Some(state.expected_origin.as_str())
    {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(next.run(request).await)
}

async fn show_form(
    State(state): State<PopupState>,
    Path(token): Path<String>,
) -> Result<Response, StatusCode> {
    if token != state.token {
        return Err(StatusCode::NOT_FOUND);
    }
    let names = state
        .store
        .names()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(page_response(
        StatusCode::OK,
        render_form(&state, &names, None),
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
    let mut submission = Submission(form.map_err(|_| StatusCode::BAD_REQUEST)?.0);
    if submission
        .0
        .get("action")
        .is_some_and(|action| action == "cancel")
    {
        finish(&state, RequestStatus::Cancelled).await;
        return Ok(page_response(StatusCode::OK, render_finished(false)));
    }
    submission.0.remove("action");

    let existing = state
        .store
        .names()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let missing: Vec<String> = state
        .fields
        .iter()
        .filter(|field| !existing.contains(&field.name))
        .filter(|field| {
            submission
                .0
                .get(&field.name)
                .is_none_or(|value| value.is_empty())
        })
        .map(|field| field.name.clone())
        .collect();
    if !missing.is_empty() {
        let message = format!("Enter a value for: {}.", missing.join(", "));
        return Ok(page_response(
            StatusCode::UNPROCESSABLE_ENTITY,
            render_form(&state, &existing, Some(&message)),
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
    Ok(page_response(StatusCode::OK, render_finished(true)))
}

async fn finish(state: &PopupState, status: RequestStatus) {
    state.status.send_replace(status);
    if let Some(shutdown) = state.shutdown.lock().await.take() {
        let _ = shutdown.send(());
    }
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
            "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
        )
        .body(Body::from(body))
        .expect("static response headers are valid")
}

fn render_form(state: &PopupState, existing: &[String], error: Option<&str>) -> String {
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
            let required = if exists { "" } else { " required" };
            let hint = if exists {
                "<small>Already stored. Leave blank to keep the current value.</small>"
            } else {
                ""
            };
            format!(
                "<label for=\"{name}\"><code>{name}</code></label>{hint}<p class=\"description\">{description}</p><input id=\"{name}\" name=\"{name}\" type=\"password\" maxlength=\"65536\" autocomplete=\"off\" spellcheck=\"false\"{required}>"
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

    layout(&format!(
        "<main><p class=\"eyebrow\">LOCAL PROJECT SECRET REQUEST</p><h1>popup-secrets-to-ai</h1><p>The coding agent asked for the following secret(s).</p><section><strong>Why</strong><p>{}</p></section>{error}<form method=\"post\" autocomplete=\"off\">{fields}<div class=\"actions\"><button type=\"submit\" name=\"action\" value=\"save\">Save secrets</button><button class=\"secondary\" type=\"submit\" name=\"action\" value=\"cancel\" formnovalidate>Cancel</button></div></form><p class=\"privacy\">Values go only to 127.0.0.1 and are saved in <code>.popup-secrets-to-ai/</code>. They are not returned to the agent.</p></main>",
        escape_html(&state.reason)
    ))
}

fn render_finished(saved: bool) -> String {
    let (title, message) = if saved {
        (
            "Secrets saved",
            "You can close this tab and return to the coding agent.",
        )
    } else {
        (
            "Request cancelled",
            "No changes were submitted. You can close this tab.",
        )
    };
    layout(&format!(
        "<main><h1>{title}</h1><p>{message}</p><p class=\"privacy\">The agent receives only the request status, never the submitted values.</p></main>"
    ))
}

fn layout(content: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><meta name=\"referrer\" content=\"no-referrer\"><title>Project secrets</title><style>color-scheme:dark;*{{box-sizing:border-box}}body{{margin:0;background:#0c111b;color:#e8edf7;font:16px/1.55 system-ui,sans-serif;display:grid;place-items:center;min-height:100vh;padding:24px}}main{{width:min(100%,640px);background:#151d2b;border:1px solid #2b3950;border-radius:18px;padding:32px;box-shadow:0 24px 80px #0008}}h1{{margin:0 0 12px;font-size:28px}}label{{display:block;font-weight:700;margin-top:24px}}section{{background:#0c111b;border-left:3px solid #8b7cff;padding:8px 16px;margin:20px 0}}input{{width:100%;margin-top:8px;background:#0c111b;color:#fff;border:1px solid #43516a;border-radius:9px;padding:12px;font:16px monospace}}input:focus{{outline:2px solid #8b7cff}}button{{border:0;border-radius:9px;background:#8b7cff;color:#0c111b;font-weight:750;padding:12px 18px;cursor:pointer}}button.secondary{{background:transparent;color:#c5cede;border:1px solid #43516a}}.actions{{display:flex;gap:12px;margin-top:28px}}.description,small,.privacy{{color:#a9b5c9}}small{{display:block;margin-top:4px}}.privacy{{font-size:13px;margin-top:24px}}.error{{color:#ffb4ab;font-weight:700}}.eyebrow{{color:#a99fff;font-size:12px;letter-spacing:.12em}}code{{overflow-wrap:anywhere}}</style></head><body>{content}</body></html>"
    )
}

fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
