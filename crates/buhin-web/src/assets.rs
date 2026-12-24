//! The three files under `/static/`, which are part of the binary.

use std::hash::{DefaultHasher, Hash, Hasher};

use axum::Router;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, ETAG, IF_NONE_MATCH};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;

use crate::app::App;
use crate::ui::{HTMX_JS, LOGO_SVG, STYLESHEET};

/// The path, the content type and the content.
const ASSETS: [(&str, &str, &str); 3] = [
    ("/static/buhin.css", "text/css; charset=utf-8", STYLESHEET),
    (
        "/static/htmx.min.js",
        "text/javascript; charset=utf-8",
        HTMX_JS,
    ),
    ("/static/logo.svg", "image/svg+xml", LOGO_SVG),
];

pub(crate) fn routes() -> Router<App> {
    let mut router = Router::new();
    for (path, media_type, content) in ASSETS {
        let mut hasher = DefaultHasher::new();
        content.hash(&mut hasher);
        let tag = format!("\"{:016x}\"", hasher.finish());
        router = router.route(
            path,
            get(move |headers: HeaderMap| async move { asset(&headers, media_type, content, tag) }),
        );
    }
    router
}

pub(crate) fn is_asset(path: &str) -> bool {
    ASSETS.iter().any(|(asset, ..)| *asset == path)
}

/// The browser asks each time whether its copy is current, so an upgrade shows at once.
fn asset(
    headers: &HeaderMap,
    media_type: &'static str,
    content: &'static str,
    tag: String,
) -> Response {
    let known = headers.get_all(IF_NONE_MATCH).iter().any(|value| {
        value
            .to_str()
            .is_ok_and(|tags| tags.split(',').any(|one| one.trim() == tag))
    });
    let caching = [(CACHE_CONTROL, "no-cache".to_owned()), (ETAG, tag)];
    if known {
        return (StatusCode::NOT_MODIFIED, caching).into_response();
    }
    (caching, [(CONTENT_TYPE, media_type)], content).into_response()
}
