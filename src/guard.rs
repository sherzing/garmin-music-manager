//! The guard against other web pages. The app has no login (spec P3), so any
//! page open in the browser could call it. It answers only requests meant
//! for it: the Host must name this app, which stops a DNS trick from reading
//! the API through another name. A request that changes something must come
//! from the app's own page: no Origin, or the app's own, and a JSON body,
//! which a plain form on another page cannot send without the browser asking
//! the app first (and the app sends no CORS headers, so the answer is no).

use std::net::IpAddr;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Request, State};
use axum::http::{Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

/// The host names the app answers to.
pub(crate) struct Guard {
    listen: IpAddr,
    /// Names besides the listen address, in lower case.
    names: Vec<String>,
}

impl Guard {
    /// Accepts the listen address, `localhost` when listening on loopback,
    /// this computer's host name, and `names` (from the dotfile).
    pub fn new(listen: IpAddr, names: &[String]) -> Guard {
        let this_computer = gethostname::gethostname().into_string().ok();
        let names = names
            .iter()
            .cloned()
            .chain(this_computer)
            .map(|n| n.trim_end_matches('.').to_ascii_lowercase())
            .filter(|n| !n.is_empty())
            .collect();
        Guard { listen, names }
    }

    fn accepts_host(&self, host: &str) -> bool {
        let name = host_name(host).trim_end_matches('.').to_ascii_lowercase();
        if let Ok(ip) = name.parse::<IpAddr>() {
            return ip == self.listen;
        }
        (name == "localhost" && self.listen.is_loopback()) || self.names.contains(&name)
    }
}

/// The name part of a Host header: without the port, and an IPv6 address
/// without its brackets.
fn host_name(host: &str) -> &str {
    if let Some(rest) = host.strip_prefix('[') {
        return rest.split(']').next().unwrap_or(rest);
    }
    match host.rsplit_once(':') {
        Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => host,
    }
}

/// `application/json`, with or without parameters such as a charset.
fn is_json(content_type: Option<&axum::http::HeaderValue>) -> bool {
    content_type
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"))
}

fn refuse(reason: String) -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(serde_json::json!({ "error": reason })),
    )
        .into_response()
}

/// Checks every request before it reaches a handler.
pub(crate) async fn check(
    State(guard): State<Arc<Guard>>,
    request: Request,
    next: Next,
) -> Response {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    if !guard.accepts_host(host) {
        return refuse(format!(
            "Refused: this app does not answer to the host name {:?}.",
            host_name(host)
        ));
    }
    let changes = !matches!(*request.method(), Method::GET | Method::HEAD);
    if changes && !is_json(request.headers().get(header::CONTENT_TYPE)) {
        return refuse(
            "Refused: a request that changes something must send JSON \
             (Content-Type: application/json)."
                .to_string(),
        );
    }
    if changes && let Some(origin) = request.headers().get(header::ORIGIN) {
        // The app's own page has the origin http://<Host>.
        let own = origin
            .to_str()
            .ok()
            .and_then(|o| o.strip_prefix("http://"))
            .is_some_and(|o| o.eq_ignore_ascii_case(host));
        if !own {
            return refuse(format!(
                "Refused: a change from another web page ({}).",
                String::from_utf8_lossy(origin.as_bytes())
            ));
        }
    }
    next.run(request).await
}
