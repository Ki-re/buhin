//! HTTP server, security headers, error responses, request logging and `GET /api/v1/server`.

use std::future::{Future, IntoFuture};
use std::io::{self, Write};
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::connect_info::Connected;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::header::{
    AUTHORIZATION, CACHE_CONTROL, CONNECTION, CONTENT_SECURITY_POLICY, CONTENT_TYPE,
    REFERRER_POLICY, RETRY_AFTER, WWW_AUTHENTICATE, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use buhin_core::error::{Error, ErrorCode, Result, StoreReason, UnavailableReason};
use buhin_core::package::VERSION as PACKAGE_VERSION;
use buhin_core::registry::{AccountInfo, ServerInfo};
use buhin_core::time::Timestamp;
use serde::Serialize;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::time::{Sleep, timeout};

use crate::auth::{Authenticated, parse_bearer_header, unauthorized_token, verify_token};
use crate::cleanup;
use crate::db::ServerDb;

pub mod packages;
pub mod publish;
pub mod search;
use crate::db::accounts::account_usage;
use crate::home::ServerHome;
use crate::limits::{Permits, RateLimiter, display_ip, normalize_ip_bucket};
use crate::settings::Settings;

/// How long requests have to finish during graceful shutdown.
const GRACE: Duration = Duration::from_secs(10);

const JSON_MEDIA_TYPE: HeaderValue = HeaderValue::from_static("application/json; charset=utf-8");
const NOSNIFF: HeaderValue = HeaderValue::from_static("nosniff");
const NO_REFERRER: HeaderValue = HeaderValue::from_static("no-referrer");
const NO_STORE: HeaderValue = HeaderValue::from_static("no-store");
const DEFAULT_CSP: HeaderValue =
    HeaderValue::from_static("default-src 'none'; frame-ancestors 'none'");

/// Sink for request and internal error logs (stderr in production, buffer in tests).
pub type LogSink = Arc<dyn Fn(&str) + Send + Sync>;

/// Shared state across HTTP handlers.
#[derive(Clone)]
pub struct AppState {
    /// Data directory paths.
    pub home: ServerHome,
    /// Validated server settings.
    pub settings: Settings,
    /// Per-address rate limiter.
    pub address_limits: Arc<RateLimiter<IpAddr>>,
    /// Per-token rate limiter.
    pub token_limits: Arc<RateLimiter<i64>>,
    /// Concurrency permits for uploads and searches.
    pub permits: Permits,
    /// Log output sink.
    pub log_sink: LogSink,
}

impl AppState {
    /// Creates fresh state for a server instance.
    pub fn new(home: ServerHome, settings: Settings, log_sink: LogSink) -> Self {
        let address_limits = Arc::new(RateLimiter::new(settings.rate_per_address));
        let token_limits = Arc::new(RateLimiter::new(settings.rate_per_token));
        let permits = Permits::new(settings.max_uploads, settings.max_searches);
        Self {
            home,
            settings,
            address_limits,
            token_limits,
            permits,
            log_sink,
        }
    }

    /// Writes one sanitized log line.
    pub fn log(&self, line: &str) {
        (self.log_sink)(line);
    }
}

/// Default log sink writing to standard error.
pub fn stderr_log_sink() -> LogSink {
    Arc::new(|line| {
        let mut stderr = io::stderr().lock();
        let _ = writeln!(stderr, "{line}");
    })
}

/// Per-request mutable log metadata filled in by handlers.
#[derive(Clone, Default)]
pub struct LogMeta {
    inner: Arc<Mutex<LogFields>>,
}

#[derive(Default)]
struct LogFields {
    account: Option<String>,
    route: Option<String>,
}

impl LogMeta {
    /// Sets the authenticated account name for the request log.
    pub fn set_account(&self, name: &str) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.account = Some(name.to_owned());
    }

    /// Sets the sanitized route label for the request log.
    pub fn set_route(&self, route: impl Into<String>) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.route = Some(route.into());
    }

    fn snapshot(&self) -> (String, String) {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (
            guard.account.clone().unwrap_or_else(|| "-".to_owned()),
            guard
                .route
                .clone()
                .unwrap_or_else(|| "(not_found)".to_owned()),
        )
    }
}

/// An HTTP error with explicit status, optional connection close, and optional stderr-only cause.
#[derive(Debug)]
pub struct HttpError {
    status: StatusCode,
    error: Error,
    close_connection: bool,
    log_cause: Option<String>,
}

impl HttpError {
    /// Maps a domain `Error` to its default HTTP error response, sanitizing `Io`/`Store`/`Internal`.
    pub fn from_error(error: Error) -> Self {
        match error.code() {
            ErrorCode::InvalidInput => Self::plain(StatusCode::UNPROCESSABLE_ENTITY, error),
            ErrorCode::Unauthorized => {
                let status = match error.details().get("reason").and_then(|v| v.as_str()) {
                    Some("scope" | "owner") => StatusCode::FORBIDDEN,
                    _ => StatusCode::UNAUTHORIZED,
                };
                Self::plain(status, error)
            }
            ErrorCode::NotFound => Self::plain(StatusCode::NOT_FOUND, error),
            ErrorCode::Conflict => Self::plain(StatusCode::CONFLICT, error),
            ErrorCode::PackageInvalid => {
                let status = if error.details().contains_key("limit") {
                    StatusCode::PAYLOAD_TOO_LARGE
                } else {
                    StatusCode::UNPROCESSABLE_ENTITY
                };
                Self::plain(status, error)
            }
            ErrorCode::Unavailable => {
                let status = match error.details().get("reason").and_then(|v| v.as_str()) {
                    Some("rate") => StatusCode::TOO_MANY_REQUESTS,
                    _ => StatusCode::SERVICE_UNAVAILABLE,
                };
                Self::plain(status, error)
            }
            ErrorCode::Busy => Self::plain(StatusCode::SERVICE_UNAVAILABLE, error),
            ErrorCode::Store => {
                let reason = error
                    .details()
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .and_then(StoreReason::from_name)
                    .unwrap_or(StoreReason::Corrupt);
                let message = match reason {
                    StoreReason::TooNew => "the server database was created by a newer version",
                    StoreReason::Upgraded => "the server database was upgraded by a newer version",
                    StoreReason::NotABuhinStore => {
                        "the server database does not belong to buhin-server"
                    }
                    StoreReason::Corrupt => "the server database or a package file is damaged",
                };
                Self {
                    status: StatusCode::INTERNAL_SERVER_ERROR,
                    error: Error::store(reason, message),
                    close_connection: false,
                    log_cause: Some(format!("store error: {error}")),
                }
            }
            ErrorCode::Io | ErrorCode::Internal => Self {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                error: Error::internal("an internal server error occurred"),
                close_connection: false,
                log_cause: Some(format!("{} error: {error}", error.code().as_str())),
            },
            _ => Self {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                error: Error::internal("an internal server error occurred"),
                close_connection: false,
                log_cause: Some(format!(
                    "unexpected error ({}): {error}",
                    error.code().as_str()
                )),
            },
        }
    }

    /// Explicit status override (e.g. 405, 408, 413, 415).
    pub fn with_status(status: StatusCode, error: Error) -> Self {
        Self::plain(status, error)
    }

    /// Upload timeout (408 `unavailable`, `timeout`).
    pub fn upload_timeout() -> Self {
        Self::plain(
            StatusCode::REQUEST_TIMEOUT,
            Error::unavailable(UnavailableReason::Timeout, "the upload timed out"),
        )
        .closing()
    }

    /// Search timeout (503 `unavailable`, `timeout`).
    pub fn search_timeout() -> Self {
        Self::plain(
            StatusCode::SERVICE_UNAVAILABLE,
            Error::unavailable(UnavailableReason::Timeout, "the search took too long")
                .with_hint("Use fewer or longer search terms."),
        )
    }

    /// Rate limit exceeded (429 `unavailable`, `rate`).
    pub fn rate_limited(retry_after_s: u64) -> Self {
        Self::plain(
            StatusCode::TOO_MANY_REQUESTS,
            Error::unavailable(UnavailableReason::Rate, "too many requests")
                .with_detail("retry_after_s", retry_after_s)
                .with_hint("Wait before sending the request again."),
        )
    }

    /// All permits for uploads or searches are in use (503 `unavailable`, `busy`).
    pub fn permits_busy(retry_after_s: u64, what: &str) -> Self {
        Self::plain(
            StatusCode::SERVICE_UNAVAILABLE,
            Error::unavailable(
                UnavailableReason::Busy,
                format!("all {what} permits are currently in use"),
            )
            .with_detail("retry_after_s", retry_after_s)
            .with_hint("Send the same request again shortly."),
        )
    }

    /// Marks the response to close the connection without waiting for more body bytes.
    pub fn closing(mut self) -> Self {
        self.close_connection = true;
        self
    }

    fn plain(status: StatusCode, error: Error) -> Self {
        Self {
            status,
            error,
            close_connection: false,
            log_cause: None,
        }
    }

    /// Converts into an HTTP response and logs any internal/store cause to `state`.
    pub fn into_response_with_log(self, state: &AppState) -> Response {
        if let Some(cause) = &self.log_cause {
            state.log(&format!("{} ERROR {cause}", Timestamp::now()));
        }
        let body = serde_json::to_vec(&self.error).unwrap_or_else(|_| {
            br#"{"code":"internal","message":"an internal server error occurred","retryable":false}"#
                .to_vec()
        });
        let mut response = (self.status, [(CONTENT_TYPE, JSON_MEDIA_TYPE)], body).into_response();
        let headers = response.headers_mut();
        if self.status == StatusCode::UNAUTHORIZED {
            headers.insert(WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        if self.error.code() == ErrorCode::Busy {
            headers.insert(RETRY_AFTER, HeaderValue::from_static("1"));
        } else if let Some(secs) = self
            .error
            .details()
            .get("retry_after_s")
            .and_then(|v| v.as_u64())
            && let Ok(value) = HeaderValue::from_str(&secs.to_string())
        {
            headers.insert(RETRY_AFTER, value);
        }
        if self.close_connection {
            headers.insert(CONNECTION, HeaderValue::from_static("close"));
        }
        response
    }
}

impl From<Error> for HttpError {
    fn from(error: Error) -> Self {
        Self::from_error(error)
    }
}

/// Serializes `value` as UTF-8 JSON with the given status code.
pub fn json_response<T: Serialize>(status: StatusCode, value: &T) -> Response {
    match serde_json::to_vec(value) {
        Ok(body) => (status, [(CONTENT_TYPE, JSON_MEDIA_TYPE)], body).into_response(),
        Err(error) => {
            let fallback = Error::internal(format!("cannot serialize response: {error}"));
            let body = serde_json::to_vec(&fallback).unwrap_or_default();
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                [(CONTENT_TYPE, JSON_MEDIA_TYPE)],
                body,
            )
                .into_response()
        }
    }
}

/// Runs blocking database or file work on Tokio's blocking pool and catches panics cleanly.
pub async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> std::result::Result<T, HttpError> {
    match tokio::task::spawn_blocking(work).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(HttpError::from_error(error)),
        Err(join_error) => Err(HttpError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            error: Error::internal("an internal server error occurred"),
            close_connection: false,
            log_cause: Some(format!("blocking task failed: {join_error}")),
        }),
    }
}

/// Extracts the effective client IP according to `--trust-proxy` (SERVER section 9).
pub fn client_ip(headers: &HeaderMap, peer: SocketAddr, trust_proxy: bool) -> IpAddr {
    if trust_proxy
        && let Some(last_header) = headers.get_all("x-forwarded-for").iter().next_back()
        && let Ok(text) = last_header.to_str()
        && let Some(entry) = text.rsplit(',').next()
        && let Ok(ip) = entry.trim().parse::<IpAddr>()
    {
        return ip;
    }
    peer.ip()
}

/// Enforces the per-address rate limit for a request.
pub fn check_address_rate(state: &AppState, ip: IpAddr) -> std::result::Result<(), HttpError> {
    let bucket = normalize_ip_bucket(ip);
    state
        .address_limits
        .take(bucket)
        .map_err(HttpError::rate_limited)
}

/// Parses an optional `Authorization: Bearer` header strictly.
///
/// Returns `Ok(None)` when absent, `Ok(Some(token))` when well-formed, or `Err(401)` if
/// multiple headers are sent or the header is malformed.
pub fn extract_bearer(headers: &HeaderMap) -> std::result::Result<Option<String>, HttpError> {
    let mut iter = headers.get_all(AUTHORIZATION).iter();
    let Some(first) = iter.next() else {
        return Ok(None);
    };
    if iter.next().is_some() {
        return Err(HttpError::from_error(unauthorized_token()));
    }
    let Ok(value) = first.to_str() else {
        return Err(HttpError::from_error(unauthorized_token()));
    };
    let Some(token) = parse_bearer_header(value) else {
        return Err(HttpError::from_error(unauthorized_token()));
    };
    Ok(Some(token.to_owned()))
}

/// Checks address limit, authenticates token if present (or required), and checks token limit.
pub async fn authenticate_request(
    state: &AppState,
    headers: &HeaderMap,
    peer: SocketAddr,
    allow_anonymous: bool,
    log_meta: &LogMeta,
) -> std::result::Result<Option<Authenticated>, HttpError> {
    let ip = client_ip(headers, peer, state.settings.trust_proxy);
    check_address_rate(state, ip)?;
    let raw_token = extract_bearer(headers)?;
    let Some(raw_token) = raw_token else {
        if allow_anonymous {
            return Ok(None);
        }
        return Err(HttpError::from_error(unauthorized_token()));
    };
    let home = state.home.clone();
    let auth = blocking(move || {
        let db = ServerDb::open(&home)?;
        verify_token(&db, &raw_token)
    })
    .await?;
    log_meta.set_account(&auth.account_name);
    state
        .token_limits
        .take(auth.token_id)
        .map_err(HttpError::rate_limited)?;
    Ok(Some(auth))
}

/// Builds the Axum router with all middleware and routes.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/api/v1/server", get(get_server))
        .route("/api/v1/packages", post(publish::publish))
        .route(
            "/api/v1/packages/{digest}",
            get(packages::package_summary).delete(publish::withdraw),
        )
        .route(
            "/api/v1/packages/{digest}/file",
            get(packages::package_file),
        )
        .route("/api/v1/search", post(search::search))
        .route(
            "/api/v1/publishers/{name}/packages",
            get(packages::publisher_packages),
        )
        .method_not_allowed_fallback(method_not_allowed)
        .fallback(not_found)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            headers_and_logging,
        ))
        .with_state(state)
}

/// Peer socket address extracted from [`TimedListener`].
#[derive(Debug, Clone, Copy)]
pub struct PeerAddr(pub SocketAddr);

impl Connected<axum::serve::IncomingStream<'_, TimedListener>> for PeerAddr {
    fn connect_info(target: axum::serve::IncomingStream<'_, TimedListener>) -> Self {
        Self(*target.remote_addr())
    }
}

async fn headers_and_logging(
    State(state): State<AppState>,
    ConnectInfo(PeerAddr(peer)): ConnectInfo<PeerAddr>,
    mut request: Request,
    next: Next,
) -> Response {
    let started = Instant::now();
    let method = request.method().clone();
    let effective_ip = display_ip(client_ip(
        request.headers(),
        peer,
        state.settings.trust_proxy,
    ));
    let log_meta = LogMeta::default();
    request.extensions_mut().insert(log_meta.clone());

    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(X_CONTENT_TYPE_OPTIONS, NOSNIFF);
    headers.insert(REFERRER_POLICY, NO_REFERRER);
    headers.insert(CACHE_CONTROL, NO_STORE);
    if !headers.contains_key(CONTENT_SECURITY_POLICY) {
        headers.insert(CONTENT_SECURITY_POLICY, DEFAULT_CSP);
    }

    let status = response.status().as_u16();
    let bytes = response
        .headers()
        .get(axum::http::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("-");
    let (account, route) = log_meta.snapshot();
    let duration_ms = started.elapsed().as_millis();
    state.log(&format!(
        "{} {effective_ip} {account} {method} {route} {status} {bytes} {duration_ms}ms",
        Timestamp::now()
    ));
    response
}

async fn get_server(
    State(state): State<AppState>,
    ConnectInfo(PeerAddr(peer)): ConnectInfo<PeerAddr>,
    headers: HeaderMap,
    request: Request,
) -> Response {
    let log_meta = request
        .extensions()
        .get::<LogMeta>()
        .cloned()
        .unwrap_or_default();
    log_meta.set_route("/api/v1/server");

    let auth = match authenticate_request(&state, &headers, peer, true, &log_meta).await {
        Ok(auth) => auth,
        Err(error) => return error.into_response_with_log(&state),
    };

    let account = match auth {
        Some(auth) => {
            let home = state.home.clone();
            let account_id = auth.account_id;
            match blocking(move || {
                let db = ServerDb::open(&home)?;
                let tx = db.begin_read()?;
                account_usage(&tx, account_id)
            })
            .await
            {
                Ok((packages, bytes)) => Some(AccountInfo {
                    name: auth.account_name,
                    scope: auth.scope,
                    packages,
                    bytes,
                }),
                Err(error) => return error.into_response_with_log(&state),
            }
        }
        None => None,
    };

    let info = ServerInfo {
        service: "buhin-server".to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        package_version: PACKAGE_VERSION,
        anonymous_read: state.settings.anonymous_read,
        limits: state.settings.server_limits(),
        account,
    };
    json_response(StatusCode::OK, &info)
}

async fn method_not_allowed(
    State(state): State<AppState>,
    ConnectInfo(PeerAddr(peer)): ConnectInfo<PeerAddr>,
    headers: HeaderMap,
) -> Response {
    let ip = client_ip(&headers, peer, state.settings.trust_proxy);
    if let Err(error) = check_address_rate(&state, ip) {
        return error.into_response_with_log(&state);
    }
    HttpError::with_status(
        StatusCode::METHOD_NOT_ALLOWED,
        Error::invalid_input("method", "this HTTP method is not allowed on this route"),
    )
    .into_response_with_log(&state)
}

async fn not_found(
    State(state): State<AppState>,
    ConnectInfo(PeerAddr(peer)): ConnectInfo<PeerAddr>,
    headers: HeaderMap,
) -> Response {
    let ip = client_ip(&headers, peer, state.settings.trust_proxy);
    if let Err(error) = check_address_rate(&state, ip) {
        return error.into_response_with_log(&state);
    }
    HttpError::from_error(Error::not_found("route", "unknown")).into_response_with_log(&state)
}

/// Serves HTTP requests until `shutdown` resolves. Calls `ready` once bound.
pub fn serve_until(
    home: ServerHome,
    settings: Settings,
    log_sink: LogSink,
    ready: impl FnOnce(SocketAddr),
    shutdown: impl Future<Output = ()>,
) -> Result<()> {
    // Open and validate the database, then run start-up clean-up before opening the port (4.7).
    let db = ServerDb::open(&home)?;
    cleanup::run(&home, &db, &log_sink)?;
    drop(db);
    if !settings.is_loopback() {
        log_sink(&format!(
            "{} WARN listening on {} with plain HTTP; place a TLS reverse proxy in front of buhin-server",
            Timestamp::now(),
            settings.bind
        ));
    }

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| Error::io(format!("cannot start the server runtime: {error}")))?;
    let result = runtime.block_on(async {
        let cannot_bind = |error: io::Error| {
            Error::io(format!("cannot listen on {}: {error}", settings.bind))
                .with_hint("Choose another --bind address or stop the process using this port.")
        };
        let tcp = TcpListener::bind(settings.bind)
            .await
            .map_err(cannot_bind)?;
        let bound = tcp.local_addr().map_err(cannot_bind)?;
        let listener = TimedListener {
            inner: tcp,
            response_pause: settings.response_pause,
            response_total: settings.response_total,
        };
        let state = AppState::new(home, settings, log_sink);
        ready(bound);
        let (stop, stopped) = oneshot::channel::<()>();
        let app = router(state).into_make_service_with_connect_info::<PeerAddr>();
        let server = axum::serve(listener, app).with_graceful_shutdown(async {
            let _ = stopped.await;
        });
        let handle = tokio::spawn(server.into_future());
        shutdown.await;
        drop(stop);
        let _ = timeout(GRACE, handle).await;
        Ok(())
    });
    runtime.shutdown_timeout(GRACE);
    result
}

/// Serves HTTP requests until Ctrl-C or SIGTERM.
pub fn serve(home: ServerHome, settings: Settings) -> Result<()> {
    let sink = stderr_log_sink();
    let ready_sink = Arc::clone(&sink);
    serve_until(
        home,
        settings,
        sink,
        move |bound| {
            ready_sink(&format!(
                "{} INFO buhin-server listening on http://{bound}",
                Timestamp::now()
            ));
        },
        shutdown_signal(),
    )
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        let ctrl_c = async {
            if tokio::signal::ctrl_c().await.is_err() {
                std::future::pending::<()>().await;
            }
        };
        let term = async {
            match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                Ok(mut sig) => {
                    let _ = sig.recv().await;
                }
                Err(_) => std::future::pending::<()>().await,
            }
        };
        tokio::select! {
            () = ctrl_c => {}
            () = term => {}
        }
    }
    #[cfg(not(unix))]
    {
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// Custom `axum::serve::Listener` wrapping every TCP socket in [`TimedStream`] to enforce
/// SERVER section 5.7 per-response write deadlines without breaking HTTP/1.1 keep-alive.
struct TimedListener {
    inner: TcpListener,
    response_pause: Duration,
    response_total: Duration,
}

impl axum::serve::Listener for TimedListener {
    type Io = TimedStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            match self.inner.accept().await {
                Ok((stream, addr)) => {
                    let _ = stream.set_nodelay(true);
                    return (
                        TimedStream::new(stream, self.response_pause, self.response_total),
                        addr,
                    );
                }
                Err(_) => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.inner.local_addr()
    }
}

/// Wraps a `TcpStream` to close stalled or overly slow HTTP responses (SERVER section 5.7).
///
/// The 10-minute total response deadline resets whenever a new request's bytes are read after
/// writing a response, so keep-alive connections can serve multiple requests safely.
struct TimedStream {
    inner: TcpStream,
    response_pause: Duration,
    response_total: Duration,
    in_response: bool,
    total_deadline: Option<Pin<Box<Sleep>>>,
    write_stall: Option<Pin<Box<Sleep>>>,
}

impl TimedStream {
    fn new(inner: TcpStream, response_pause: Duration, response_total: Duration) -> Self {
        Self {
            inner,
            response_pause,
            response_total,
            in_response: false,
            total_deadline: None,
            write_stall: None,
        }
    }

    fn ensure_response_started(&mut self) {
        if !self.in_response {
            self.in_response = true;
            self.total_deadline = Some(Box::pin(tokio::time::sleep(self.response_total)));
        }
    }

    fn check_total_deadline(&mut self, cx: &mut Context<'_>) -> bool {
        if let Some(deadline) = self.total_deadline.as_mut()
            && deadline.as_mut().poll(cx).is_ready()
        {
            return true;
        }
        false
    }

    fn poll_write_stall(&mut self, cx: &mut Context<'_>) -> bool {
        let stall = self
            .write_stall
            .get_or_insert_with(|| Box::pin(tokio::time::sleep(self.response_pause)));
        stall.as_mut().poll(cx).is_ready()
    }
}

impl AsyncRead for TimedStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let poll = Pin::new(&mut self.inner).poll_read(cx, buf);
        if matches!(poll, Poll::Ready(Ok(()))) && buf.filled().len() > before && self.in_response {
            // New request bytes arrived on a keep-alive connection: reset per-response timers.
            self.in_response = false;
            self.total_deadline = None;
            self.write_stall = None;
        }
        poll
    }
}

impl AsyncWrite for TimedStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.ensure_response_started();
        if self.check_total_deadline(cx) {
            return Poll::Ready(Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "response exceeded total write time limit",
            )));
        }
        match Pin::new(&mut self.inner).poll_write(cx, buf) {
            Poll::Ready(Ok(n)) => {
                if n > 0 {
                    self.write_stall = None;
                }
                Poll::Ready(Ok(n))
            }
            Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
            Poll::Pending => {
                if self.poll_write_stall(cx) || self.check_total_deadline(cx) {
                    return Poll::Ready(Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "response write stalled",
                    )));
                }
                Poll::Pending
            }
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if self.in_response && self.check_total_deadline(cx) {
            return Poll::Ready(Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "response exceeded total write time limit",
            )));
        }
        match Pin::new(&mut self.inner).poll_flush(cx) {
            Poll::Ready(result) => {
                if result.is_ok() {
                    self.write_stall = None;
                }
                Poll::Ready(result)
            }
            Poll::Pending => {
                if self.in_response && (self.poll_write_stall(cx) || self.check_total_deadline(cx))
                {
                    return Poll::Ready(Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "response flush stalled",
                    )));
                }
                Poll::Pending
            }
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forwarded_for_honours_trust_proxy_and_last_entry() {
        let peer: SocketAddr = "127.0.0.1:12345".parse().unwrap();
        let mut headers = HeaderMap::new();
        headers.append(
            "x-forwarded-for",
            HeaderValue::from_static("198.51.100.1, 203.0.113.5"),
        );
        headers.append(
            "x-forwarded-for",
            HeaderValue::from_static("198.51.100.2, ::ffff:203.0.113.7"),
        );
        assert_eq!(client_ip(&headers, peer, false), peer.ip());
        assert_eq!(
            client_ip(&headers, peer, true),
            "::ffff:203.0.113.7".parse::<IpAddr>().unwrap()
        );

        let mut bad = HeaderMap::new();
        bad.insert("x-forwarded-for", HeaderValue::from_static("not-an-ip"));
        assert_eq!(client_ip(&bad, peer, true), peer.ip());
    }

    #[test]
    fn io_and_store_errors_are_sanitized_to_generic_500() {
        let dir = tempfile::tempdir().unwrap();
        let home = ServerHome::resolve(Some(dir.path().to_path_buf())).unwrap();
        let logs = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink_logs = Arc::clone(&logs);
        let state = AppState::new(
            home,
            Settings::from_args(crate::settings::ServeArgs::default()).unwrap(),
            Arc::new(move |line| sink_logs.lock().unwrap().push(line.to_owned())),
        );
        let err = HttpError::from_error(Error::io("cannot open `/secret/server/path/buhin.db`"));
        let resp = err.into_response_with_log(&state);
        assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert!(
            logs.lock()
                .unwrap()
                .iter()
                .any(|line| line.contains("/secret/server/path/buhin.db"))
        );

        for reason in [
            StoreReason::TooNew,
            StoreReason::Upgraded,
            StoreReason::NotABuhinStore,
            StoreReason::Corrupt,
        ] {
            let store_err =
                HttpError::from_error(Error::store(reason, "details with /secret/path"));
            assert_eq!(store_err.status, StatusCode::INTERNAL_SERVER_ERROR);
            assert_eq!(store_err.error.code(), ErrorCode::Store);
            assert_eq!(store_err.error.details()["reason"], reason.as_str());
            assert!(!store_err.error.message().contains("/secret/path"));
        }
    }
}
