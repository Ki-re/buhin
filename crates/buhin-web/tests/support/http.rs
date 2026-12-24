//! Requests against the router, without a socket.

use std::io;
use std::net::SocketAddr;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, HeaderValue, Method, Request, StatusCode};
use buhin_core::home::Home;
use buhin_core::testkit::{TestHome, assert_store_consistent};
use buhin_web::{App, Config, protect, router};
use http_body_util::BodyExt;
use http_body_util::channel::Channel;
use serde_json::Value;
use tokio::runtime::Runtime;
use tower::ServiceExt;

pub const HOST: &str = "127.0.0.1:7341";
pub const PUBLIC_HOST: &str = "buhin.example.com";
pub const TOKEN: &str = "0123456789abcdef0123456789abcdef";

/// A store of its own behind a server.
pub struct Site {
    pub router: Router,
    pub runtime: Runtime,
    host: &'static str,
    home: TestHome,
}

/// How the server is reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// `127.0.0.1` without a token.
    Loopback,
    /// `127.0.0.1` with a token.
    LoopbackWithToken,
    /// `https://buhin.example.com` with a token.
    Public,
}

impl Site {
    /// The whole server on a loopback address.
    pub fn new() -> Self {
        Self::reached(Reach::Loopback)
    }

    /// The whole server.
    pub fn reached(reach: Reach) -> Self {
        Self::build(reach, router)
    }

    /// A server with these pages only.
    pub fn with(routes: Router<App>) -> Self {
        Self::build(Reach::Loopback, |app| protect(routes, app))
    }

    fn build(reach: Reach, router: impl FnOnce(App) -> Router) -> Self {
        let home = TestHome::new();
        let is_public = reach == Reach::Public;
        let bind = if is_public { "0.0.0.0:7341" } else { HOST };
        let bind: SocketAddr = bind.parse().unwrap();
        let config = Config {
            home: home.home().clone(),
            bind,
            public_origin: is_public.then(|| format!("https://{PUBLIC_HOST}")),
            token: (reach != Reach::Loopback).then(|| TOKEN.to_owned()),
        };
        Self {
            router: router(App::new(&config, bind).unwrap()),
            runtime: tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
            host: if is_public { PUBLIC_HOST } else { HOST },
            home,
        }
    }

    pub fn home(&self) -> &Home {
        self.home.home()
    }

    /// Sends a request as it is.
    #[track_caller]
    pub fn send(&self, request: Request<Body>) -> Answer {
        self.runtime.block_on(answer(self.router.clone(), request))
    }

    /// Sends a request whose body stops after `start` and never ends. Returns the answer and how
    /// long it took on a clock that runs ahead whenever nothing else is left to do. It fails when
    /// there is no answer within an hour of that clock.
    #[track_caller]
    pub fn send_and_stall(&self, request: Request<Body>, start: Vec<u8>) -> (Answer, Duration) {
        let (mut sender, body) = Channel::<Bytes, io::Error>::new(1);
        let request = request.map(|_| Body::new(body));
        self.runtime.block_on(async {
            tokio::time::pause();
            let before = tokio::time::Instant::now();
            if !start.is_empty() {
                sender.send_data(start.into()).await.unwrap();
            }
            let answer = answer(self.router.clone(), request);
            let answer = tokio::time::timeout(Duration::from_secs(3600), answer).await;
            (answer.unwrap(), before.elapsed())
        })
    }

    /// A request with the right host.
    pub fn request(&self, method: Method, path: &str) -> Request<Body> {
        let request = Request::builder().method(method).uri(path);
        request
            .header("host", self.host)
            .body(Body::empty())
            .unwrap()
    }

    #[track_caller]
    pub fn get(&self, path: &str) -> Answer {
        self.send(self.request(Method::GET, path))
    }

    /// The request that calls an operation.
    pub fn call_request(&self, op: &str, input: &Value) -> Request<Body> {
        let mut request = self.request(Method::POST, &format!("/api/v1/ops/{op}"));
        set(&mut request, "content-type", "application/json");
        *request.body_mut() = Body::from(input.to_string());
        request
    }

    #[track_caller]
    pub fn call(&self, op: &str, input: &Value) -> Answer {
        self.send(self.call_request(op, input))
    }

    /// The output of a call that has to succeed.
    #[track_caller]
    pub fn output(&self, op: &str, input: &Value) -> Value {
        let answer = self.call(op, input);
        assert_eq!(answer.status, 200, "{}", answer.text());
        answer.json()
    }

    /// The request that sends a form.
    pub fn form_request(&self, path: &str, fields: &[(&str, &str)]) -> Request<Body> {
        let mut request = self.request(Method::POST, path);
        set(
            &mut request,
            "content-type",
            "application/x-www-form-urlencoded",
        );
        let pairs: Vec<_> = fields
            .iter()
            .map(|(name, value)| format!("{}={}", encoded(name), encoded(value)))
            .collect();
        *request.body_mut() = Body::from(pairs.join("&"));
        request
    }

    #[track_caller]
    pub fn post(&self, path: &str, fields: &[(&str, &str)]) -> Answer {
        self.send(self.form_request(path, fields))
    }

    #[track_caller]
    pub fn assert_consistent(&self) {
        assert_store_consistent(self.home());
    }
}

fn encoded(text: &str) -> String {
    text.bytes().map(|byte| format!("%{byte:02X}")).collect()
}

/// Sends a request to a router.
pub async fn answer(router: Router, request: Request<Body>) -> Answer {
    let (parts, body) = router.oneshot(request).await.unwrap().into_parts();
    Answer {
        status: parts.status,
        headers: parts.headers,
        body: body.collect().await.unwrap().to_bytes().to_vec(),
    }
}

/// Replaces a header.
pub fn set(request: &mut Request<Body>, name: &'static str, value: &str) {
    let value = HeaderValue::from_bytes(value.as_bytes()).unwrap();
    request.headers_mut().insert(name, value);
}

/// A complete response.
#[derive(Debug)]
pub struct Answer {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

impl Answer {
    pub fn text(&self) -> &str {
        std::str::from_utf8(&self.body).unwrap()
    }

    #[track_caller]
    pub fn json(&self) -> Value {
        assert_eq!(
            self.header("content-type"),
            "application/json; charset=utf-8"
        );
        serde_json::from_slice(&self.body).unwrap()
    }

    /// Checks an error of the API and returns its object.
    #[track_caller]
    pub fn error(&self, status: u16, code: &str) -> Value {
        assert_eq!(self.status, status, "{}", self.text());
        let error = self.json();
        assert_eq!(error["code"], code, "{error}");
        assert!(!error["message"].as_str().unwrap().is_empty());
        error
    }

    /// The only header of this name, or an empty text.
    #[track_caller]
    pub fn header(&self, name: &str) -> &str {
        let values: Vec<_> = self.headers.get_all(name).iter().collect();
        assert!(values.len() <= 1, "{name}: {values:?}");
        values.first().map_or("", |value| value.to_str().unwrap())
    }

    /// The value of the hidden input `name` of the first form.
    #[track_caller]
    pub fn hidden(&self, name: &str) -> String {
        self.attribute(&format!("input[type=hidden][name={name}]"), "value")
    }

    /// An attribute of the first element that matches.
    #[track_caller]
    pub fn attribute(&self, selector: &str, name: &str) -> String {
        let html = scraper::Html::parse_document(self.text());
        let selector = scraper::Selector::parse(selector).unwrap();
        let element = html.select(&selector).next().expect("an element");
        element.attr(name).expect("an attribute").to_owned()
    }

    /// The text of every element that matches.
    pub fn texts(&self, selector: &str) -> Vec<String> {
        let html = scraper::Html::parse_document(self.text());
        let selector = scraper::Selector::parse(selector).unwrap();
        html.select(&selector)
            .map(|element| element.text().collect())
            .collect()
    }
}
