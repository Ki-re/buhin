//! The rules that hold for every request, whatever its address (ARCHITECTURE section 7).

use axum::extract::{Request, State};
use axum::http::header::{
    AUTHORIZATION, CACHE_CONTROL, CONTENT_SECURITY_POLICY, COOKIE, HOST, ORIGIN, REFERRER_POLICY,
    X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use buhin_core::Error;

use crate::app::{App, same_secret};
use crate::{api, assets, login, page, problem};

const SEC_FETCH_SITE: HeaderName = HeaderName::from_static("sec-fetch-site");
const HX_REQUEST: HeaderName = HeaderName::from_static("hx-request");

const POLICY: HeaderValue = HeaderValue::from_static(
    "default-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; \
     frame-ancestors 'none'",
);

/// Refuses a request that breaks rules 1, 2 or 6, and adds the headers of rule 5 to every answer.
pub(crate) async fn guard(State(app): State<App>, request: Request, next: Next) -> Response {
    let is_asset = assets::is_asset(request.uri().path());
    let mut response = match refusal(&app, &request) {
        Some(refusal) => refusal,
        None => next.run(request).await,
    };
    let has_asset =
        is_asset && [StatusCode::OK, StatusCode::NOT_MODIFIED].contains(&response.status());
    let headers = response.headers_mut();
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(REFERRER_POLICY, HeaderValue::from_static("same-origin"));
    // A download has a stricter one.
    headers.entry(CONTENT_SECURITY_POLICY).or_insert(POLICY);
    // No route decides this for itself: the inventory is private, and an old page is wrong.
    if !has_asset {
        headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}

fn refusal(app: &App, request: &Request) -> Option<Response> {
    let path = request.uri().path();
    if let Err(error) = check_source(app, request.method(), request.headers()) {
        return Some(if api::is_api(path) {
            api::error_response(StatusCode::FORBIDDEN, &error)
        } else {
            problem::refused(StatusCode::FORBIDDEN)
        });
    }
    let token = app.token()?;
    if path == login::PATH || assets::is_asset(path) {
        return None;
    }
    if api::is_api(path) {
        return (!has_bearer(request.headers(), token)).then(api::unauthorized);
    }
    if has_session(request.headers(), app.session()) {
        return None;
    }
    // htmx would follow a redirect and look for its list on the login page. An error status makes
    // it show the page that comes with it.
    Some(if request.headers().contains_key(HX_REQUEST) {
        login::page(app, StatusCode::UNAUTHORIZED, None)
    } else {
        page::see_other(HeaderValue::from_static(login::PATH))
    })
}

/// Rules 1 and 2: the request is for this server, and a page of it sent it.
fn check_source(app: &App, method: &Method, headers: &HeaderMap) -> Result<(), Error> {
    let own = only(headers, &HOST).and_then(|host| app.origin_of(host));
    let Some(own) = own else {
        return Err(refuse(
            "host",
            "the request is for another host",
            format!("Send it to {}.", app.address()),
        ));
    };
    if method == Method::GET || method == Method::HEAD {
        return Ok(());
    }
    if headers.contains_key(ORIGIN) && !only(headers, &ORIGIN).is_some_and(|origin| own.is(origin))
    {
        return Err(refuse(
            "origin",
            "the request comes from another site",
            "Send no Origin header, or that of this server.",
        ));
    }
    let from_here = |site: &HeaderValue| site == "same-origin" || site == "none";
    if !headers.get_all(SEC_FETCH_SITE).iter().all(from_here) {
        return Err(refuse(
            "sec-fetch-site",
            "the request comes from another site",
            "A browser sends it so when the page that started it is not one of this server.",
        ));
    }
    Ok(())
}

fn refuse(header: &str, message: &str, hint: impl Into<String>) -> Error {
    Error::invalid_input(header, message).with_hint(hint)
}

/// The value of a header that occurs once.
pub(crate) fn only<'a>(headers: &'a HeaderMap, name: &HeaderName) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?;
    values.next().is_none().then(|| value.to_str().ok())?
}

fn has_bearer(headers: &HeaderMap, token: &str) -> bool {
    only(headers, &AUTHORIZATION)
        .and_then(|value| value.split_once(' '))
        .is_some_and(|(scheme, given)| {
            scheme.eq_ignore_ascii_case("bearer") && same_secret(given.trim(), token)
        })
}

fn has_session(headers: &HeaderMap, session: &str) -> bool {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|cookie| cookie.trim().split_once('='))
        .any(|(name, value)| name == login::COOKIE_NAME && same_secret(value, session))
}

/// Answers an address that has no route.
pub(crate) async fn unknown_address(request: Request) -> Response {
    let path = request.uri().path();
    if api::is_api(path) {
        let error = Error::not_found("address", path).with_hint(
            "GET /api/v1/ops lists the operations; call one with POST /api/v1/ops/NAME.",
        );
        return api::error_response(StatusCode::NOT_FOUND, &error);
    }
    problem::no_page(StatusCode::NOT_FOUND)
}

/// Answers an address that has routes for other methods. The router adds `Allow`.
pub(crate) async fn wrong_method(request: Request) -> Response {
    if api::is_api(request.uri().path()) {
        let message = format!("this address does not take {}", request.method());
        let error = Error::invalid_input("method", message)
            .with_hint("The Allow header names the methods. Call an operation with POST.");
        return api::error_response(StatusCode::METHOD_NOT_ALLOWED, &error);
    }
    problem::no_page(StatusCode::METHOD_NOT_ALLOWED)
}
