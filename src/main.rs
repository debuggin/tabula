//! A memory for AI agents, served over MCP (`POST /mcp`). `GET /health` answers once it serves.
//!
//! Its settings are environment variables, all of them needed:
//! - `UTEKE_STORE`: the SQLite file
//! - `UTEKE_MODEL`: the folder with the embedding model
//! - `UTEKE_LISTEN`: address and port
//! - `UTEKE_ONNX_RUNTIME`: the ONNX Runtime library
//! - `UTEKE_AUTH_TOKEN`, `UTEKE_READ_ONLY_TOKEN`: the bearer tokens for every tool, and for those that only read

mod embed;
mod mcp;
mod store;
mod tools;

use std::io::Read;
use std::path::PathBuf;

use sha2::{Digest, Sha256};
use tiny_http::{Header, Method, Request, Response, Server};

/// The longest message that is read.
const LONGEST: u64 = 1024 * 1024;

struct Tokens {
    full: [u8; 32],
    read_only: [u8; 32],
}

fn main() {
    if let Err(cause) = run() {
        eprintln!("uteke-serve: {cause}");
        std::process::exit(1);
    }
}

fn setting(name: &str) -> Result<String, String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty()).ok_or_else(|| format!("{name} is not set"))
}

fn run() -> Result<(), String> {
    let listen = setting("UTEKE_LISTEN")?;
    let tokens = Tokens { full: digest(&setting("UTEKE_AUTH_TOKEN")?), read_only: digest(&setting("UTEKE_READ_ONLY_TOKEN")?) };
    let tools = tools::Tools {
        store: store::Store::open(&PathBuf::from(setting("UTEKE_STORE")?))?,
        embedder: embed::Embedder::load(&PathBuf::from(setting("UTEKE_MODEL")?), &PathBuf::from(setting("UTEKE_ONNX_RUNTIME")?))?,
    };
    let server = Server::http(&listen).map_err(|e| format!("listen on {listen}: {e}"))?;
    let threads = std::thread::available_parallelism().map_err(|e| format!("count the processors: {e}"))?;
    eprintln!("uteke-serve {} on {listen}", env!("CARGO_PKG_VERSION"));
    std::thread::scope(|scope| {
        for _ in 0..threads.get() {
            scope.spawn(|| {
                loop {
                    match server.recv() {
                        Ok(request) => serve(&tools, &tokens, request),
                        Err(e) => eprintln!("a connection failed: {e}"),
                    }
                }
            });
        }
    });
    Ok(())
}

fn digest(token: &str) -> [u8; 32] {
    Sha256::digest(token.trim().as_bytes()).into()
}

fn header<'a>(request: &'a Request, name: &'static str) -> Option<&'a str> {
    request.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str().trim())
}

/// Some(true): read-only. The digests are compared, so the time it takes says nothing about the token.
fn read_only(tokens: &Tokens, request: &Request) -> Option<bool> {
    let (scheme, token) = header(request, "Authorization")?.split_once(' ')?;
    let given = digest(token);
    match scheme.eq_ignore_ascii_case("Bearer") {
        true if given == tokens.full => Some(false),
        true if given == tokens.read_only => Some(true),
        _ => None,
    }
}

fn serve(tools: &tools::Tools, tokens: &Tokens, mut request: Request) {
    let named = |name: &str, value: &str| Header::from_bytes(name, value).expect("a header of ours");
    let plain = |status: u16, text: &str| Response::from_string(text).with_status_code(status);
    let response = match (request.url(), request.method()) {
        ("/health", Method::Get) => plain(200, "ok"),
        ("/mcp", Method::Post) => match read_only(tokens, &request) {
            None => plain(401, "a valid bearer token is needed").with_header(named("WWW-Authenticate", "Bearer")),
            Some(read_only) => {
                let project = header(&request, "Project").filter(|p| !p.is_empty()).map(str::to_string);
                let mut message = String::new();
                match request.as_reader().take(LONGEST + 1).read_to_string(&mut message) {
                    Err(e) => plain(400, &format!("the message could not be read: {e}")),
                    Ok(_) if message.len() as u64 > LONGEST => plain(413, "the message is longer than 1 MiB"),
                    Ok(_) => match mcp::answer(tools, &message, &mcp::Caller { read_only, project: project.as_deref() }) {
                        Some(answer) => plain(200, &answer).with_header(named("Content-Type", "application/json")),
                        None => plain(202, ""),
                    }
                    .with_header(named("MCP-Protocol-Version", mcp::PROTOCOL)),
                }
            }
        },
        ("/mcp", _) => plain(405, "only POST").with_header(named("Allow", "POST")),
        _ => plain(404, "there is only /mcp"),
    };
    if let Err(e) = request.respond(response) {
        eprintln!("an answer did not arrive: {e}");
    }
}
