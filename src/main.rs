//! A memory for AI agents, served over MCP (`POST /mcp`). `POST /caller` takes the note of Claude Code's hook,
//! `POST /rulings` checks a turn for unsaved rulings with the built-in decision model, and `GET /health` answers once it serves.
//!
//! Its settings are environment variables, all of them needed:
//! - `TABULA_STORE`: the SQLite file
//! - `TABULA_MODEL`: the folder with the embedding model
//! - `TABULA_LISTEN`: address and port
//! - `TABULA_ONNX_RUNTIME`: the ONNX Runtime library
//! - `TABULA_DECISION_MODEL`: the file of the model that says whether a text holds more than one thing
//! - `TABULA_LLAMA_SERVER`: the program that runs it
//! - `TABULA_AUTH_TOKEN`, `TABULA_READ_ONLY_TOKEN`: the bearer tokens for every tool, and for those that only read

mod broad;
mod caller;
mod embed;
mod health;
mod ids;
mod mcp;
mod rulings;
mod store;
mod tools;
mod wrong;

use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

/// The longest message that is read.
const LONGEST: usize = 1024 * 1024;

struct App {
    tools: tools::Tools,
    notes: caller::Notes,
    full: [u8; 32],
    read_only: [u8; 32],
}

fn main() {
    let result = if std::env::args_os().nth(1).as_deref() == Some("health".as_ref()) {
        setting("TABULA_LISTEN").and_then(|listen| {
            use std::net::ToSocketAddrs;
            let address = listen.to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("no listen address")?;
            health::check(address)
        })
    } else {
        run()
    };
    if let Err(cause) = result {
        eprintln!("tabula: {cause}");
        std::process::exit(1);
    }
}

fn setting(name: &str) -> Result<String, String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty()).ok_or_else(|| format!("{name} is not set"))
}

#[tokio::main]
async fn run() -> Result<(), String> {
    // First of all, so that a wish to stop also counts while the models load.
    let stop = told_to_stop().map_err(|e| format!("listen for the signal to stop: {e}"))?;
    let listen = setting("TABULA_LISTEN")?;
    let listener = TcpListener::bind(&listen).await.map_err(|e| format!("listen on {listen}: {e}"))?;
    let mut problem = "server credentials unavailable";
    let (app, closed) = match prepare(&mut problem).await {
        Ok(ready) => ready,
        Err(cause) => {
            eprintln!("tabula: {problem}: {cause}");
            health::failed(listener, problem, stop).await;
            return Err(cause);
        }
    };
    // A note has the arguments of the call in it, and more.
    let told = post(told).layer(DefaultBodyLimit::max(2 * LONGEST));
    let check = post(rulings).layer(DefaultBodyLimit::max(2 * LONGEST));
    let routes = Router::new()
        .route("/mcp", post(mcp).layer(DefaultBodyLimit::max(LONGEST)))
        .route("/caller", told)
        .route("/rulings", check)
        .with_state(Arc::new(app))
        .merge(health::routes(None));
    eprintln!("tabula {} on {listen}", env!("CARGO_PKG_VERSION"));
    serve(listener, routes, stop, closed).await?;
    eprintln!("tabula stopped");
    Ok(())
}

async fn prepare(problem: &mut &'static str) -> Result<(App, JoinHandle<Result<(), String>>), String> {
    let (full, read_only) = (digest(&setting("TABULA_AUTH_TOKEN")?), digest(&setting("TABULA_READ_ONLY_TOKEN")?));
    *problem = "store unavailable";
    let mut store = store::Store::open(&PathBuf::from(setting("TABULA_STORE")?))?;
    *problem = "embedding model unavailable";
    let embedder = embed::Embedder::load(&PathBuf::from(setting("TABULA_MODEL")?), &PathBuf::from(setting("TABULA_ONNX_RUNTIME")?)).await?;
    *problem = "decision model unavailable";
    let broad = broad::Broad::new(setting("TABULA_LLAMA_SERVER")?.into(), setting("TABULA_DECISION_MODEL")?.into())?;
    *problem = "search index unavailable";
    let renewed = store.renew_vectors(&embedder).await?;
    if renewed > 0 {
        eprintln!("made {renewed} vectors anew");
    }
    let (store, closed) = store::Owner::new(store);
    let app = App { tools: tools::Tools { store, embedder, broad }, notes: caller::Notes::new(), full, read_only };
    Ok((app, closed))
}

/// Serves until `stop`. Then it takes no new calls, answers those that run, and returns once the store is `closed`.
async fn serve(
    listener: TcpListener,
    routes: Router,
    stop: impl Future<Output = ()> + Send + 'static,
    closed: JoinHandle<Result<(), String>>,
) -> Result<(), String> {
    axum::serve(listener, routes).with_graceful_shutdown(stop).await.map_err(|e| format!("serve: {e}"))?;
    closed.await.map_err(|e| format!("close the store: {e}"))?
}

/// What ends when the program is asked to stop. The first process of a container gets only the signals it listens for.
#[cfg(unix)]
fn told_to_stop() -> std::io::Result<impl Future<Output = ()>> {
    use tokio::signal::unix::{SignalKind, signal};
    let (mut terminate, mut ctrl_c) = (signal(SignalKind::terminate())?, signal(SignalKind::interrupt())?);
    Ok(async move {
        tokio::select! {
            _ = terminate.recv() => {}
            _ = ctrl_c.recv() => {}
        }
    })
}

#[cfg(windows)]
fn told_to_stop() -> std::io::Result<impl Future<Output = ()>> {
    use tokio::signal::windows;
    let (mut ctrl_c, mut ctrl_break) = (windows::ctrl_c()?, windows::ctrl_break()?);
    let (mut close, mut shutdown) = (windows::ctrl_close()?, windows::ctrl_shutdown()?);
    Ok(async move {
        tokio::select! {
            _ = ctrl_c.recv() => {}
            _ = ctrl_break.recv() => {}
            _ = close.recv() => {}
            _ = shutdown.recv() => {}
        }
    })
}

fn digest(token: &str) -> [u8; 32] {
    Sha256::digest(token.trim().as_bytes()).into()
}

/// Some(true): read-only. The digests are compared, so the time it takes says nothing about the token.
fn check_token(full: [u8; 32], read_only: [u8; 32], headers: &HeaderMap) -> Option<bool> {
    let (scheme, token) = headers.get(header::AUTHORIZATION)?.to_str().ok()?.split_once(' ')?;
    let given = digest(token);
    match scheme.eq_ignore_ascii_case("Bearer") {
        true if given == full => Some(false),
        true if given == read_only => Some(true),
        _ => None,
    }
}

fn read_only(app: &App, headers: &HeaderMap) -> Option<bool> {
    check_token(app.full, app.read_only, headers)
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

async fn check_rulings(broad: &broad::Broad, full: [u8; 32], read_only: [u8; 32], headers: &HeaderMap, body: &str) -> Response {
    if check_token(full, read_only, headers).is_none() {
        return no_token();
    }
    match rulings::missing(broad, body).await {
        Ok(found) => ([(header::CONTENT_TYPE, "application/json")], serde_json::json!({"rulings": found}).to_string()).into_response(),
        Err(wrong::Wrong::Refused(why)) => (StatusCode::BAD_REQUEST, why).into_response(),
        Err(wrong::Wrong::Broke(why)) => (StatusCode::SERVICE_UNAVAILABLE, why).into_response(),
    }
}

async fn rulings(State(app): State<Arc<App>>, headers: HeaderMap, body: String) -> Response {
    check_rulings(&app.tools.broad, app.full, app.read_only, &headers, &body).await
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

#[cfg(test)]
mod tests {
    use axum::routing::get;
    use std::net::SocketAddr;
    use std::path::Path;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;
    use tokio::sync::oneshot;

    use super::*;

    async fn ask(address: SocketAddr, path: &str) -> TcpStream {
        let mut line = TcpStream::connect(address).await.unwrap();
        line.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes()).await.unwrap();
        line
    }

    /// Whether SQLite's own files lie beside the store, as they do while it is open or when it was not closed.
    fn is_open(file: &Path) -> bool {
        ["-wal", "-shm"].iter().any(|end| PathBuf::from(format!("{}{end}", file.display())).exists())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn told_to_stop_it_answers_what_runs_and_closes_the_store() {
        let file = std::env::temp_dir().join(format!("tabula-stop-{}.db", uuid::Uuid::now_v7()));
        for is_called in [false, true] {
            let (store, closed) = store::Owner::new(store::Store::open(&file).unwrap());
            // A call to /slow has the store at work from `began` until `go`.
            let (began, begun) = oneshot::channel();
            let (go, wait) = std::sync::mpsc::channel::<()>();
            let work = std::sync::Mutex::new(Some((began, wait)));
            let slow = async |State(app): State<Arc<(store::Owner, _)>>| {
                let work: &std::sync::Mutex<Option<(oneshot::Sender<()>, std::sync::mpsc::Receiver<()>)>> = &app.1;
                let (began, wait) = work.lock().unwrap().take().unwrap();
                let done = app.0.with(move |_| {
                    began.send(()).unwrap();
                    wait.recv().unwrap();
                    "done"
                });
                done.await
            };
            let routes = Router::new().route("/health", get("ok")).route("/slow", get(slow)).with_state(Arc::new((store, work)));
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let (stop, stopped) = oneshot::channel::<()>();
            let server = tokio::spawn(serve(listener, routes, async { _ = stopped.await }, closed));

            // One line that is kept after an answer, and one on which nothing was ever said.
            let mut kept = ask(address, "/health").await;
            assert!(kept.read(&mut [0; 1000]).await.unwrap() > 0);
            let _silent = TcpStream::connect(address).await.unwrap();
            assert!(is_open(&file));
            if is_called {
                let mut line = ask(address, "/slow").await;
                begun.await.unwrap();
                stop.send(()).unwrap();
                assert_eq!(kept.read(&mut [0; 1000]).await.unwrap(), 0, "it is closed while the call still runs");
                assert!(!server.is_finished());
                go.send(()).unwrap();
                let mut answer = String::new();
                line.read_to_string(&mut answer).await.unwrap();
                assert!(answer.starts_with("HTTP/1.1 200 ") && answer.ends_with("done"), "{answer}");
            } else {
                stop.send(()).unwrap();
            }
            server.await.unwrap().unwrap();
            assert!(!is_open(&file));
        }
        std::fs::remove_file(file).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn rulings_endpoint_checks_auth_and_maps_outcomes() {
        let dummy = std::env::temp_dir().join(format!("tabula-rulings-dummy-{}", uuid::Uuid::now_v7()));
        std::fs::write(&dummy, b"not a program").unwrap();
        let broad = broad::Broad::new(dummy.clone(), dummy.clone()).unwrap();
        let state = Arc::new((broad, digest("rw-secret"), digest("ro-secret")));
        let route = post(|State(state): State<Arc<(broad::Broad, [u8; 32], [u8; 32])>>, headers: HeaderMap, body: String| async move {
            check_rulings(&state.0, state.1, state.2, &headers, &body).await
        })
        .layer(DefaultBodyLimit::max(2 * LONGEST));
        let routes = Router::new().route("/rulings", route).with_state(state);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (stop, stopped) = oneshot::channel::<()>();
        let server = tokio::spawn(async move {
            axum::serve(listener, routes).with_graceful_shutdown(async { _ = stopped.await }).await.unwrap();
        });

        let post_rulings = |auth: Option<&str>, body: &str| {
            let auth = auth.map(str::to_string);
            let body = body.to_string();
            async move {
                let mut line = TcpStream::connect(address).await.unwrap();
                let auth_line = auth.map_or_else(String::new, |token| format!("Authorization: Bearer {token}\r\n"));
                let request = format!(
                    "POST /rulings HTTP/1.0\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n{auth_line}Content-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                line.write_all(request.as_bytes()).await.unwrap();
                let mut reply = String::new();
                line.read_to_string(&mut reply).await.unwrap();
                reply
            }
        };

        let missing = post_rulings(None, r#"{"messages":[]}"#).await;
        assert!(missing.starts_with("HTTP/1.1 401 ") || missing.starts_with("HTTP/1.0 401 "), "{missing}");
        let wrong = post_rulings(Some("bad-token"), r#"{"messages":[]}"#).await;
        assert!(wrong.starts_with("HTTP/1.1 401 ") || wrong.starts_with("HTTP/1.0 401 "), "{wrong}");
        let bad_json = post_rulings(Some("rw-secret"), "{not json").await;
        assert!(bad_json.starts_with("HTTP/1.1 400 ") || bad_json.starts_with("HTTP/1.0 400 "), "{bad_json}");
        for token in ["rw-secret", "ro-secret"] {
            let ok = post_rulings(Some(token), r#"{"messages":[]}"#).await;
            assert!(ok.starts_with("HTTP/1.1 200 ") || ok.starts_with("HTTP/1.0 200 "), "{ok}");
            assert!(ok.ends_with(r#"{"rulings":[]}"#), "{ok}");
        }
        let broke = post_rulings(Some("rw-secret"), r#"{"messages":[{"owner":"Every file goes in kiwi."}]}"#).await;
        assert!(broke.starts_with("HTTP/1.1 503 ") || broke.starts_with("HTTP/1.0 503 "), "{broke}");
        assert!(broke.contains("the decision model:"), "{broke}");

        stop.send(()).unwrap();
        server.await.unwrap();
        std::fs::remove_file(dummy).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn each_signal_to_stop_is_heard() {
        for signal in ["TERM", "INT"] {
            let stop = told_to_stop().unwrap();
            let kill = format!("kill -{signal} {}", std::process::id());
            assert!(std::process::Command::new("sh").args(["-c", &kill]).status().unwrap().success());
            stop.await;
        }
    }
}
