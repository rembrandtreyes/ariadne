//! Serving: the embedded single-page app and the per-request security layer.
//!
//! - Every file under `src/dashboard/static/` is embedded and served by one
//!   handler; unknown non-API paths fall back to `index.html` (SPA routing).
//! - Every request must carry a loopback `Host` for this port (DNS-rebinding
//!   guard), and every response carries the security headers.

use std::borrow::Cow;
use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use rust_embed::Embed;

use crate::dashboard::api::ApiError;

#[derive(Embed)]
#[folder = "src/dashboard/static/"]
struct Assets;

pub const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; script-src 'self'; \
     style-src 'self'; img-src 'self' data:; font-src 'self'; connect-src 'self'; \
     base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

const INDEX: &str = "index.html";
const NO_CACHE: &str = "no-cache";

/// Paths of every embedded asset.
pub fn embedded_paths() -> Vec<String> {
    let mut paths: Vec<String> = Assets::iter().map(|p| p.into_owned()).collect();
    paths.sort();
    paths
}

/// MIME type by file extension.
pub fn mime_for(path: &str) -> &'static str {
    let ext = path
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "woff2" => "font/woff2",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// Strong ETag from a content hash.
pub fn etag_for(hash: &[u8; 32]) -> String {
    let hex: String = hash[..16].iter().map(|b| format!("{b:02x}")).collect();
    format!("\"{hex}\"")
}

/// Whether an `If-None-Match` header matches `etag` (weak comparison).
fn if_none_match_hits(value: Option<&HeaderValue>, etag: &str) -> bool {
    let Some(value) = value.and_then(|v| v.to_str().ok()) else {
        return false;
    };
    value
        .split(',')
        .map(str::trim)
        .any(|tag| tag == "*" || tag.trim_start_matches("W/") == etag)
}

/// Response for a non-index asset: `no-cache` plus an ETag, `304` when the
/// client's `If-None-Match` already holds it.
pub fn asset_response(
    path: &str,
    data: Cow<'static, [u8]>,
    etag: &str,
    if_none_match: Option<&HeaderValue>,
) -> Response {
    if if_none_match_hits(if_none_match, etag) {
        return (
            StatusCode::NOT_MODIFIED,
            [(header::ETAG, etag), (header::CACHE_CONTROL, NO_CACHE)],
        )
            .into_response();
    }
    (
        [
            (header::CONTENT_TYPE, mime_for(path)),
            (header::CACHE_CONTROL, NO_CACHE),
            (header::ETAG, etag),
        ],
        data,
    )
        .into_response()
}

fn index_response() -> Response {
    match Assets::get(INDEX) {
        Some(file) => (
            [
                (header::CONTENT_TYPE, mime_for(INDEX)),
                (header::CACHE_CONTROL, NO_CACHE),
            ],
            file.data,
        )
            .into_response(),
        None => {
            ApiError::not_found("Dashboard assets are missing from this build.").into_response()
        }
    }
}

/// A relative asset path with no traversal or odd segments.
fn is_plain_relative(path: &str) -> bool {
    !path.contains('\\')
        && path
            .split('/')
            .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

/// Fallback for every path no API route matched: unknown `/api/` paths are
/// a JSON 404; an embedded file is served as itself; anything else gets
/// `index.html`.
pub async fn static_handler(uri: Uri, headers: HeaderMap) -> Response {
    let path = uri.path();
    if path == "/api" || path.starts_with("/api/") {
        return ApiError::not_found("Unknown API endpoint.").into_response();
    }
    let rel = path.trim_start_matches('/');
    if !rel.is_empty() && rel != INDEX && is_plain_relative(rel) {
        if let Some(file) = Assets::get(rel) {
            let etag = etag_for(&file.metadata.sha256_hash());
            return asset_response(rel, file.data, &etag, headers.get(header::IF_NONE_MATCH));
        }
    }
    index_response()
}

/// The two `Host` values this dashboard answers to.
#[derive(Debug, Clone)]
pub struct HostAllowlist {
    allowed: [String; 2],
}

impl HostAllowlist {
    pub fn for_port(port: u16) -> Self {
        Self {
            allowed: [format!("127.0.0.1:{port}"), format!("localhost:{port}")],
        }
    }

    pub fn allows(&self, host: &str) -> bool {
        self.allowed.iter().any(|a| a == host)
    }
}

/// Add the security headers every response carries.
pub fn apply_security_headers(headers: &mut HeaderMap) {
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CONTENT_SECURITY_POLICY),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
}

/// Middleware: reject any request whose `Host` (and URI authority, when the
/// request line carries one) is not this dashboard's loopback origin with
/// `421 Misdirected Request`, then stamp the security headers on whatever
/// response goes out.
pub async fn guard(State(allow): State<Arc<HostAllowlist>>, req: Request, next: Next) -> Response {
    let host_header = req
        .headers()
        .get(header::HOST)
        .map(|v| v.to_str().ok().is_some_and(|h| allow.allows(h)));
    let authority = req.uri().authority().map(|a| allow.allows(a.as_str()));
    let allowed = match (host_header, authority) {
        (None, None) => false,
        (h, a) => h.unwrap_or(true) && a.unwrap_or(true),
    };

    let mut response = if allowed {
        next.run(req).await
    } else {
        ApiError::misdirected().into_response()
    };
    apply_security_headers(response.headers_mut());
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traversal_paths_are_rejected() {
        assert!(is_plain_relative("js/app.js"));
        assert!(!is_plain_relative("../Cargo.toml"));
        assert!(!is_plain_relative("a//b"));
        assert!(!is_plain_relative("a\\b"));
    }

    #[test]
    fn if_none_match_parsing() {
        let etag = "\"abc\"";
        let hit = HeaderValue::from_static("W/\"abc\", \"zzz\"");
        assert!(if_none_match_hits(Some(&hit), etag));
        let miss = HeaderValue::from_static("\"zzz\"");
        assert!(!if_none_match_hits(Some(&miss), etag));
        assert!(!if_none_match_hits(None, etag));
    }
}
