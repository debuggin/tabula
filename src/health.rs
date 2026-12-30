//! The image uses the server itself to ask its own HTTP listener for readiness.
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::Duration;

use axum::Router;
use axum::http::StatusCode;
use axum::routing::get;
use tokio::net::TcpListener;

/// A fatal startup error must still reach Docker's health log. Leave one check
/// interval plus its timeout for the probe, then exit with the original error.
pub async fn failed(listener: TcpListener, problem: &'static str, stop: impl Future<Output = ()> + Send + 'static) {
    let report = axum::serve(listener, routes(Some(problem))).with_graceful_shutdown(stop);
    let _ = tokio::time::timeout(Duration::from_secs(15), report).await;
}

/// Only the server knows when it has opened the store and loaded the models.
/// The address says nothing about the data or the underlying error.
pub fn routes(problem: Option<&'static str>) -> Router {
    let answer = match problem {
        Some(why) => (StatusCode::SERVICE_UNAVAILABLE, why),
        None => (StatusCode::OK, "ok"),
    };
    Router::new().route("/health", get(answer))
}

pub fn check(mut address: SocketAddr) -> Result<(), String> {
    if address.ip().is_unspecified() {
        address.set_ip(if address.is_ipv4() { Ipv4Addr::LOCALHOST.into() } else { Ipv6Addr::LOCALHOST.into() });
    }
    let reply = ask(address).map_err(|e| format!("GET /health on {address}: {e}"))?;
    let (headers, body) = reply.split_once("\r\n\r\n").ok_or("no HTTP answer from /health")?;
    let status = headers.split_whitespace().nth(1);
    if status == Some("200") && body == "ok" { Ok(()) } else { Err(format!("/health: {} {body}", status.unwrap_or("no status"))) }
}

fn ask(address: SocketAddr) -> std::io::Result<String> {
    // Report a stalled server before Docker's five-second timeout.
    let timeout = Duration::from_secs(4);
    let mut stream = TcpStream::connect_timeout(&address, timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    write!(stream, "GET /health HTTP/1.0\r\nHost: {address}\r\nConnection: close\r\n\r\n")?;
    let mut reply = String::new();
    stream.read_to_string(&mut reply)?;
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn probe(routes: Router) -> Result<(), String> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut address = listener.local_addr().unwrap();
        address.set_ip(Ipv4Addr::UNSPECIFIED.into());
        let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let result = tokio::task::spawn_blocking(move || check(address)).await.unwrap();
        server.abort();
        result
    }

    #[tokio::test]
    async fn health_needs_no_token_and_uses_the_configured_port() {
        probe(routes(None)).await.unwrap();
        let cause = probe(routes(Some("store unavailable"))).await.unwrap_err();
        assert_eq!(cause, "/health: 503 store unavailable");
    }

    #[tokio::test]
    async fn health_requires_both_the_status_and_the_answer() {
        assert!(probe(Router::new().route("/health", get("loading"))).await.is_err());
        assert!(probe(routes(Some("ok"))).await.is_err());
    }
}
