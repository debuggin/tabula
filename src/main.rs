//! A memory for AI agents, served over MCP (`POST /mcp`). `POST /caller` takes the note of Claude Code's hook, and `GET /health` answers
//! once it serves.
//!
//! Its settings are environment variables, all of them needed:
//! - `UTEKE_STORE`: the SQLite file
//! - `UTEKE_MODEL`: the folder with the embedding model
//! - `UTEKE_LISTEN`: address and port
//! - `UTEKE_ONNX_RUNTIME`: the ONNX Runtime library
//! - `UTEKE_DECISION_MODEL`: the file of the model that says whether a text holds more than one thing
//! - `UTEKE_LLAMA_SERVER`: the program that runs it
//! - `UTEKE_AUTH_TOKEN`, `UTEKE_READ_ONLY_TOKEN`: the bearer tokens for every tool, and for those that only read

mod broad;
mod caller;
mod embed;
mod ids;
mod mcp;
mod store;
mod tools;

use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use sha2::{Digest, Sha256};

/// The longest message that is read.
const LONGEST: usize = 1024 * 1024;

struct App {
    tools: tools::Tools,
    notes: caller::Notes,
    full: [u8; 32],
    read_only: [u8; 32],
}

#[tokio::main]
async fn main() {
    if let Err(cause) = run().await {
        eprintln!("uteke-serve: {cause}");
        std::process::exit(1);
    }
}

fn setting(name: &str) -> Result<String, String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty()).ok_or_else(|| format!("{name} is not set"))
}

async fn run() -> Result<(), String> {
    let listen = setting("UTEKE_LISTEN")?;
    let (full, read_only) = (digest(&setting("UTEKE_AUTH_TOKEN")?), digest(&setting("UTEKE_READ_ONLY_TOKEN")?));
    let mut store = store::Store::open(&PathBuf::from(setting("UTEKE_STORE")?))?;
    let embedder = embed::Embedder::load(&PathBuf::from(setting("UTEKE_MODEL")?), &PathBuf::from(setting("UTEKE_ONNX_RUNTIME")?))?;
    let broad = broad::Broad::new(setting("UTEKE_LLAMA_SERVER")?.into(), setting("UTEKE_DECISION_MODEL")?.into())?;
    let renewed = store.renew_vectors(&embedder).await?;
    if renewed > 0 {
        eprintln!("made {renewed} vectors anew");
    }
    let app =
        App { tools: tools::Tools { store: store::Owner::new(store), embedder, broad }, notes: caller::Notes::new(), full, read_only };
    // A note has the arguments of the call in it, and more.
    let told = post(told).layer(DefaultBodyLimit::max(2 * LONGEST));
    let routes = Router::new()
        .route("/health", get("ok"))
        .route("/mcp", post(mcp).layer(DefaultBodyLimit::max(LONGEST)))
        .route("/caller", told)
        .with_state(Arc::new(app));
    let listener = tokio::net::TcpListener::bind(&listen).await.map_err(|e| format!("listen on {listen}: {e}"))?;
    eprintln!("uteke-serve {} on {listen}", env!("CARGO_PKG_VERSION"));
    axum::serve(listener, routes).await.map_err(|e| format!("serve on {listen}: {e}"))
}

fn digest(token: &str) -> [u8; 32] {
    Sha256::digest(token.trim().as_bytes()).into()
}

/// Some(true): read-only. The digests are compared, so the time it takes says nothing about the token.
fn read_only(app: &App, headers: &HeaderMap) -> Option<bool> {
    let (scheme, token) = headers.get(header::AUTHORIZATION)?.to_str().ok()?.split_once(' ')?;
    let given = digest(token);
    match scheme.eq_ignore_ascii_case("Bearer") {
        true if given == app.full => Some(false),
        true if given == app.read_only => Some(true),
        _ => None,
    }
}

fn no_token() -> Response {
    (StatusCode::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, "Bearer")], "a valid bearer token is needed").into_response()
}

async fn told(State(app): State<Arc<App>>, headers: HeaderMap, note: String) -> Response {
    if read_only(&app, &headers).is_none() {
        return no_token();
    }
    match app.notes.keep(&note) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(why) => (StatusCode::BAD_REQUEST, why).into_response(),
    }
}

async fn mcp(State(app): State<Arc<App>>, headers: HeaderMap, message: String) -> Response {
    let Some(read_only) = read_only(&app, &headers) else {
        return no_token();
    };
    let project = headers.get("Project").and_then(|p| p.to_str().ok()).map(str::trim).filter(|p| !p.is_empty());
    let version = [("MCP-Protocol-Version", mcp::PROTOCOL)];
    match mcp::answer(&app.tools, &message, &mcp::Caller { read_only, project, notes: &app.notes }).await {
        Some(answer) => (version, [(header::CONTENT_TYPE, "application/json")], answer).into_response(),
        None => (StatusCode::ACCEPTED, version).into_response(),
    }
}
