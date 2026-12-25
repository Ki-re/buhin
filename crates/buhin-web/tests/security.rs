//! The rules of ARCHITECTURE section 7, each with requests that break it.
#![cfg(test)]

mod support;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderValue, Method, Request, StatusCode};
use buhin_core::id::PartId;
use buhin_core::ops::projects::{ProjectCreate, ProjectCreateInput};
use buhin_core::ops::stock::{StockSet, StockSetInput};
use buhin_web::page::{Notice, get, html, post, redirect};
use buhin_web::problem::{FormPlace, answer};
use maud::html as markup;
use serde_json::json;
use support::forms::UNKNOWN;
use support::http::{Answer, HOST, PUBLIC_HOST, Reach, Site, TOKEN, set};

const LIST: &str = "/api/v1/ops";

fn with(mut request: Request<Body>, headers: &[(&'static str, &str)]) -> Request<Body> {
    for (name, value) in headers {
        set(&mut request, name, value);
    }
    request
}

#[test]
fn only_requests_for_this_server_are_answered() {
    let site = Site::new();
    let status = |host: &str| {
        let request = site.request(Method::GET, LIST);
        site.send(with(request, &[("host", host)])).status
    };
    for host in [
        "127.0.0.1:7341",
        "localhost:7341",
        "LOCALHOST:7341",
        "[::1]:7341",
    ] {
        assert_eq!(status(host), 200, "{host}");
    }
    for host in [
        "",
        "evil.example",
        // A name of an attacker that resolves to this machine.
        "evil.example:7341",
        "127.0.0.1.evil.example:7341",
        "localhost.:7341",
        "127.0.0.1",
        "127.0.0.1:80",
        "0.0.0.0:7341",
        "me@127.0.0.1:7341",
        "ñ",
    ] {
        assert_eq!(status(host), 403, "{host}");
    }
    let mut missing = site.request(Method::GET, LIST);
    missing.headers_mut().remove("host");
    let mut twice = site.request(Method::GET, LIST);
    let second = HeaderValue::from_static(HOST);
    twice.headers_mut().append("host", second);
    for request in [missing, twice] {
        let error = site.send(request).error(403, "invalid_input");
        assert_eq!(error["details"]["field"], "host");
    }
    let page = with(site.request(Method::GET, "/"), &[("host", "evil.example")]);
    assert_eq!(site.send(page).texts("h1"), ["Request refused"]);
}

#[test]
fn a_public_server_has_its_public_name_only() {
    let site = Site::reached(Reach::Public);
    let status = |host: &str| {
        let request = site.request(Method::GET, "/login");
        site.send(with(request, &[("host", host)])).status
    };
    for host in [PUBLIC_HOST, "buhin.example.com:443"] {
        assert_eq!(status(host), 200, "{host}");
    }
    for host in [
        HOST,
        "localhost:7341",
        "0.0.0.0:7341",
        "buhin.example.com:80",
        "example.com",
    ] {
        assert_eq!(status(host), 403, "{host}");
    }
}

#[test]
fn a_write_comes_from_a_page_of_this_server_or_from_no_page() {
    let site = Site::new();
    let send = |headers: &[(&'static str, &str)]| {
        site.send(with(site.call_request("store_info", &json!({})), headers))
    };
    for headers in [
        &[][..],
        &[("origin", "http://127.0.0.1:7341")],
        &[("sec-fetch-site", "same-origin")],
        &[("sec-fetch-site", "none")],
        &[
            ("host", "localhost:7341"),
            ("origin", "http://localhost:7341"),
        ],
    ] {
        assert_eq!(send(headers).status, 200, "{headers:?}");
    }
    for (header, value) in [
        ("origin", "null"),
        ("origin", ""),
        ("origin", "http://evil.example"),
        ("origin", "http://127.0.0.1"),
        ("origin", "https://127.0.0.1:7341"),
        ("origin", "http://127.0.0.1:7341/"),
        // Another name of this machine is another origin.
        ("origin", "http://localhost:7341"),
        ("sec-fetch-site", "cross-site"),
        ("sec-fetch-site", "same-site"),
        ("sec-fetch-site", ""),
    ] {
        let error = send(&[(header, value)]).error(403, "invalid_input");
        assert_eq!(error["details"]["field"], header, "{value}");
    }
    for method in [Method::PUT, Method::DELETE] {
        let request = site.request(method, LIST);
        let request = with(request, &[("origin", "http://evil.example")]);
        let error = site.send(request).error(403, "invalid_input");
        assert_eq!(error["details"]["field"], "origin");
    }
    let mut twice = site.call_request("store_info", &json!({}));
    for _ in 0..2 {
        let origin = HeaderValue::from_static("http://127.0.0.1:7341");
        twice.headers_mut().append("origin", origin);
    }
    assert_eq!(site.send(twice).status, 403);
    // A link on another site may lead here.
    let link = site.request(Method::GET, LIST);
    let link = with(link, &[("sec-fetch-site", "cross-site")]);
    assert_eq!(site.send(link).status, 200);
}

/// A page with one form that counts stock, and a page that writes although it is only looked at.
fn stock_pages() -> Router<buhin_web::App> {
    let count = |request: &buhin_web::page::PageRequest, quantity: i64| {
        request.run::<StockSet>(StockSetInput {
            part_id: request.id("id", "part")?,
            quantity,
            note: String::new(),
        })
    };
    Router::new()
        .route(
            "/parts/{id}",
            get(|request| {
                let csrf = request.csrf();
                let page = markup! { input type="hidden" name="csrf" value=(csrf); };
                Ok(html(StatusCode::OK, page))
            }),
        )
        .route(
            "/parts/{id}/stock",
            post(
                move |request, values| {
                    count(request, values.get("quantity").parse().unwrap())?;
                    let target = format!("/parts/{}", request.param("id"));
                    Ok(redirect(target, Notice::StockRecorded)?)
                },
                |request, values, failure| {
                    let form = FormPlace {
                        not_done: "the stock was not changed",
                        ..FormPlace::default()
                    };
                    let buhin_web::problem::Answer::Form(problem) = answer(request, failure, &form)
                    else {
                        panic!("the form again");
                    };
                    let key = request.submitted_key();
                    let page = markup! {
                        (problem.alert)
                        input type="hidden" name="csrf" value=(request.csrf());
                        input type="hidden" name="idempotency_key" value=(key);
                        input name="quantity" value=(values.get("quantity"));
                    };
                    Ok(html(problem.status, page))
                },
            ),
        )
        .route(
            "/parts/{id}/edit",
            get(move |request| {
                request.id::<PartId>("id", "part")?;
                // It needs no idempotency key, so nothing but the method can refuse it.
                request.run::<ProjectCreate>(ProjectCreateInput {
                    name: "written".to_owned(),
                    slug: None,
                    description: String::new(),
                    currency: None,
                })?;
                Ok(html(StatusCode::OK, markup! { "done" }))
            }),
        )
}

/// The site, the address of a part with 5 pieces, and the CSRF token of the pages.
fn stock_site() -> (Site, String, String) {
    let site = Site::with(stock_pages());
    let part = site_part(&site);
    let page = format!("/parts/{part}");
    let csrf = site.get(&page).hidden("csrf");
    (site, page, csrf)
}

fn site_part(site: &Site) -> String {
    let buhin = buhin_core::Buhin::open(site.home()).unwrap();
    let input = json!({ "name": "a", "category": "other", "initial_stock": 5,
        "idempotency_key": "part" });
    let output = buhin.call("part_create", input, &Default::default());
    output.unwrap()["part"]["id"].as_str().unwrap().to_owned()
}

fn stock(site: &Site, page: &str) -> i64 {
    let buhin = buhin_core::Buhin::open(site.home()).unwrap();
    let id = page.strip_prefix("/parts/").unwrap();
    let output = buhin.call("part_get", json!({ "part_id": id }), &Default::default());
    output.unwrap()["part"]["on_hand"].as_i64().unwrap()
}

#[test]
fn a_form_needs_the_token_of_its_page() {
    let (site, page, csrf) = stock_site();
    let action = format!("{page}/stock");
    let other_process = "0".repeat(64);
    for wrong in [
        None,
        Some(""),
        Some("x"),
        Some(&csrf[1..]),
        Some(&other_process),
    ] {
        let mut fields = vec![("quantity", "7"), ("idempotency_key", "k")];
        fields.extend(wrong.map(|csrf| ("csrf", csrf)));
        let answer = site.post(&action, &fields);
        assert_eq!(answer.status, 403);
        assert!(answer.texts(".alert-title")[0].contains("open for too long"));
        // The page now has a token that works, and what was entered.
        assert_eq!(answer.hidden("csrf"), csrf);
        assert_eq!(answer.hidden("idempotency_key"), "k");
        assert_eq!(answer.attribute("input[name=quantity]", "value"), "7");
        assert_eq!(stock(&site, &page), 5);
    }
    // One in the address does not count.
    let action_with_token = format!("{action}?csrf={csrf}&idempotency_key=k");
    let answer = site.post(
        &action_with_token,
        &[("quantity", "7"), ("idempotency_key", "k")],
    );
    assert_eq!(answer.status, 403);
    let fields = [("quantity", "7"), ("idempotency_key", "k"), ("csrf", &csrf)];
    let answer = site.post(&action, &fields);
    assert_eq!(answer.status, 303);
    assert_eq!(
        answer.header("location"),
        format!("{page}?notice=stock-recorded")
    );
    assert_eq!(stock(&site, &page), 7);
    site.assert_consistent();
}

#[test]
fn a_form_needs_an_idempotency_key_and_uses_it() {
    let (site, page, csrf) = stock_site();
    let action = format!("{page}/stock");
    let too_long = "k".repeat(129);
    for key in [None, Some(""), Some("  \n"), Some("ñ"), Some(&too_long)] {
        let mut fields = vec![("quantity", "7"), ("csrf", csrf.as_str())];
        fields.extend(key.map(|key| ("idempotency_key", key)));
        let answer = site.post(&action, &fields);
        assert_eq!(answer.status, 400, "{key:?}");
        assert_eq!(answer.texts("h1"), ["Request refused"]);
        assert_eq!(stock(&site, &page), 5);
    }
    let submit = |quantity: &str| {
        let fields = [
            ("quantity", quantity),
            ("idempotency_key", "k"),
            ("csrf", &csrf),
        ];
        site.post(&action, &fields)
    };
    assert_eq!(submit("7").status, 303);
    assert_eq!(submit("7").status, 303);
    let buhin = buhin_core::Buhin::open(site.home()).unwrap();
    let log = buhin
        .call("stock_log", json!({}), &Default::default())
        .unwrap();
    assert_eq!(log["total"], 2, "the first stock and one count");
    assert_eq!(log["items"][0]["actor"], "web", "{log}");
    // The same key with another value keeps the key, so a third submit changes nothing either.
    let answer = submit("8");
    assert_eq!(answer.status, 409);
    assert_eq!(answer.hidden("idempotency_key"), "k");
    assert_eq!(stock(&site, &page), 7);
    site.assert_consistent();
}

#[test]
fn a_get_request_never_writes() {
    let (site, page, _) = stock_site();
    for method in [Method::GET, Method::HEAD] {
        let answer = site.send(site.request(method, &format!("{page}/edit")));
        assert_eq!(answer.status, 500);
        let buhin = buhin_core::Buhin::open(site.home()).unwrap();
        let projects = buhin.call("project_list", json!({}), &Default::default());
        assert_eq!(projects.unwrap()["total"], 0);
    }
    // The address of a form is not a page.
    let answer = site.get(&format!("{page}/stock?quantity=1"));
    assert_eq!(answer.status, 405);
    assert_eq!(answer.header("allow"), "POST");
    assert_eq!(stock(&site, &page), 5);
    site.assert_consistent();
}

fn bearer(site: &Site, value: &str) -> Answer {
    let request = site.request(Method::GET, LIST);
    site.send(with(request, &[("authorization", value)]))
}

#[test]
fn the_api_needs_the_bearer_token() {
    for reach in [Reach::Public, Reach::LoopbackWithToken] {
        let site = Site::reached(reach);
        for value in [format!("Bearer {TOKEN}"), format!("bearer  {TOKEN}")] {
            assert_eq!(bearer(&site, &value).status, 200);
        }
        let session = log_in(&site);
        for value in [
            "",
            "Bearer",
            "Bearer ",
            TOKEN,
            &format!("Basic {TOKEN}"),
            &format!("Bearer {}", &TOKEN[1..]),
            &format!("Bearer {TOKEN}0"),
            &format!("Bearer {}", session.trim_start_matches("buhin_session=")),
        ] {
            let answer = bearer(&site, value);
            let error = answer.error(401, "invalid_input");
            assert_eq!(answer.header("www-authenticate"), "Bearer");
            assert!(error["hint"].as_str().unwrap().contains("Authorization"));
        }
        for path in [
            LIST,
            "/api/x",
            &format!("{LIST}?token={TOKEN}&access_token={TOKEN}"),
        ] {
            let request = site.request(Method::GET, path);
            let answer = site.send(with(request, &[("cookie", &session)]));
            answer.error(401, "invalid_input");
        }
        let write = site.call("project_create", &json!({ "name": "x" }));
        write.error(401, "invalid_input");
        assert!(!site.home().database().exists());
    }
}

/// The cookie that the login gives.
fn log_in(site: &Site) -> String {
    let csrf = site.get("/login").hidden("csrf");
    let answer = site.post("/login", &[("csrf", &csrf), ("token", TOKEN)]);
    assert_eq!(answer.status, 303);
    let cookie = answer.header("set-cookie");
    cookie.split(';').next().unwrap().to_owned()
}

#[test]
fn a_page_needs_the_cookie_of_the_login() {
    let site = Site::reached(Reach::Public);
    let session = log_in(&site);
    let get = |path: &str, headers: &[(&'static str, &str)]| {
        site.send(with(site.request(Method::GET, path), headers))
    };
    for cookie in [session.clone(), format!("a=b; {session}; c")] {
        assert_eq!(get("/", &[("cookie", &cookie)]).status, 200);
    }
    let with_token = format!("buhin_session={TOKEN}");
    let bearer = format!("Bearer {TOKEN}");
    for headers in [
        &[][..],
        &[("cookie", "")],
        &[("cookie", "buhin_session=")],
        &[("cookie", &with_token)],
        &[("cookie", &session.to_uppercase())],
        &[("authorization", &bearer)],
    ] {
        let answer = get("/parts", headers);
        assert_eq!(answer.status, 303, "{headers:?}");
        assert_eq!(answer.header("location"), "/login");
    }
    for path in [
        &format!("/?token={TOKEN}"),
        "/%61pi/v1/ops",
        "/static/../parts",
        "/static/x",
        "/login/",
        "//login",
    ] {
        assert_eq!(get(path, &[]).status, 303, "{path}");
    }
    for path in ["/login", "/static/buhin.css", "/static/logo.svg"] {
        assert_eq!(get(path, &[]).status, 200, "{path}");
    }
    let write = site.post("/parts", &[("name", "x")]);
    assert_eq!(
        (write.status.as_u16(), write.header("location")),
        (303, "/login")
    );
}

#[test]
fn a_list_request_without_the_cookie_shows_the_login_in_its_page() {
    let site = Site::reached(Reach::Public);
    let request = site.request(Method::GET, "/parts?query=x");
    let answer = site.send(with(request, &[("hx-request", "true")]));
    assert_eq!(answer.status, 401);
    // The configuration of htmx puts this element in the place of the one with the same id.
    assert_eq!(answer.texts("#main h1"), ["Log in"]);
    assert_eq!(answer.attribute("#main form", "action"), "/login");
}

#[test]
fn every_answer_has_the_headers() {
    let policy = "default-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; \
                  frame-ancestors 'none'";
    let site = Site::new();
    let public = Site::reached(Reach::Public);
    let (stock, page, csrf) = stock_site();
    let tag = site.get("/static/buhin.css").header("etag").to_owned();
    let not_modified = with(
        site.request(Method::GET, "/static/buhin.css"),
        &[("if-none-match", &tag)],
    );
    let refused = with(site.request(Method::GET, "/"), &[("host", "x")]);
    let form = [
        ("quantity", "7"),
        ("idempotency_key", "k"),
        ("csrf", &*csrf),
    ];
    for (answer, status) in [
        (stock.get(&page), 200),
        (stock.post(&format!("{page}/stock"), &form), 303),
        (stock.get(&format!("{page}/edit")), 500),
        (public.get("/login"), 200),
        (public.get("/"), 303),
        (public.get(LIST), 401),
        (site.get(LIST), 200),
        (site.call("part_get", &json!({})), 400),
        (site.get("/static/buhin.css"), 200),
        (site.send(not_modified), 304),
        (site.get("/nowhere"), 404),
        (site.get("/api/nowhere"), 404),
        (site.send(site.request(Method::PUT, LIST)), 405),
        (site.send(site.request(Method::OPTIONS, LIST)), 405),
        (site.send(refused), 403),
    ] {
        assert_eq!(answer.status, status);
        assert_eq!(answer.header("content-security-policy"), policy);
        assert_eq!(answer.header("x-content-type-options"), "nosniff");
        assert_eq!(answer.header("referrer-policy"), "same-origin");
        // The tag of a static file saves sending it again.
        let caching = match answer.header("etag") {
            "" => "no-store",
            _ => "no-cache",
        };
        assert_eq!(answer.header("cache-control"), caching);
        let cors = |name: &&axum::http::HeaderName| name.as_str().starts_with("access-control");
        assert_eq!(answer.headers.keys().find(cors), None);
    }
    stock.assert_consistent();
}

/// The addresses of all routes. The router tells them only through `Debug`.
fn routes(router: &Router) -> Vec<String> {
    let text = format!("{router:?}");
    let quoted = text.split('"').skip(1).step_by(2);
    let mut paths: Vec<_> = quoted
        // The one with a star is the address of every other request.
        .filter(|text| text.starts_with('/') && !text.contains("{*"))
        .map(str::to_owned)
        .collect();
    paths.sort_unstable();
    paths.dedup();
    paths
}

#[test]
fn no_answer_of_any_route_is_stored() {
    let site = Site::new();
    let part = site.add_part(json!({}));
    let offer = site.add_offer(&part, json!({}));
    let slug = site.add_project("Lamp");
    let line = json!({ "project": slug, "lines": [{ "part_id": part, "quantity": 1 }] });
    site.output("bom_set_lines", &line);
    let form = site.page(&format!("/parts/{part}")).form("#file-form");
    let added = site.submit_file(&form, "a.txt", b"a");
    assert_eq!(added.status, 303);
    assert_eq!(added.header("cache-control"), "no-store");
    let file = site.stored(&part)["attachments"][0]["id"].take();
    let file = file.as_str().unwrap();

    let paths = routes(&site.router);
    for known in ["/", "/login", "/parts/{id}", "/api/v1/ops/{op}"] {
        assert!(paths.iter().any(|path| path == known), "{known}: {paths:?}");
    }
    for path in &paths {
        let of_known = path
            .replace("{id}", &part)
            .replace("{part_id}", &part)
            .replace("{offer_id}", &offer)
            .replace("{attachment_id}", file)
            .replace("{slug}", &slug)
            .replace("{op}", "store_info");
        assert!(!of_known.contains('{'), "name a record for {path}");
        let of_unknown: Vec<_> = path
            .split('/')
            .map(|segment| match segment.starts_with('{') {
                true => UNKNOWN,
                false => segment,
            })
            .collect();
        let of_unknown = of_unknown.join("/");

        let query = match path.ends_with("/export") {
            true => "?format=csv",
            false => "",
        };
        let page = site.get(&format!("{of_known}{query}"));
        let is_static = path.starts_with("/static/");
        let is_right = match path.as_str() {
            // This site needs no login.
            "/login" => page.status == 404,
            _ => page.status.is_success() || page.status == 405,
        };
        assert!(is_right, "{path}: {}", page.status);
        let caching = if is_static { "no-cache" } else { "no-store" };
        assert_eq!(page.header("cache-control"), caching, "{path}");

        let foreign = with(
            site.request(Method::GET, &of_known),
            &[("host", "evil.example")],
        );
        let foreign = site.send(foreign);
        assert_eq!(foreign.status, 403, "{path}");
        let mut others = vec![foreign, site.post(&of_known, &[])];
        if of_unknown != *path {
            let missing = site.get(&of_unknown);
            assert!([404, 405].contains(&missing.status.as_u16()), "{path}");
            others.extend([missing, site.post(&of_unknown, &[])]);
        }
        for answer in others {
            let status = answer.status;
            assert_eq!(
                answer.header("cache-control"),
                "no-store",
                "{path}: {status}"
            );
        }
    }
    let called = site.call("store_info", &json!({}));
    assert_eq!(called.status, 200);
    assert_eq!(called.header("cache-control"), "no-store");
    site.assert_consistent();
}

#[test]
fn a_route_cannot_let_its_answer_be_stored() {
    let page = |_: &buhin_web::page::PageRequest| {
        let mut page = html(StatusCode::OK, markup! { "private" });
        let public = HeaderValue::from_static("public, max-age=60");
        page.headers_mut().insert("cache-control", public);
        Ok(page)
    };
    let site = Site::with(Router::new().route("/parts", get(page)));
    let answer = site.get("/parts");
    assert_eq!(answer.status, 200);
    assert_eq!(answer.header("cache-control"), "no-store");
}

#[test]
fn hostile_requests_are_answered() {
    let site = Site::new();
    let (stock, ..) = stock_site();
    let long = format!("/{}", "a".repeat(60_000));
    for path in ["/%", "/%zz", "/%ff%fe", "/a%00b", "/\\\\evil", &long] {
        assert_eq!(site.get(path).status, 404, "{path:.20}");
    }
    assert_eq!(site.get("/?%=%ff&&=&x").status, 200);
    for id in ["%ff", "%00", "..", "%2e%2e%2f", "x"] {
        assert_eq!(stock.get(&format!("/parts/{id}/edit")).status, 404, "{id}");
    }
    for name in [
        "cookie",
        "origin",
        "sec-fetch-site",
        "idempotency-key",
        "content-type",
    ] {
        let mut request = site.call_request("store_info", &json!({}));
        let bytes = HeaderValue::from_bytes(b"\xff\xfe").unwrap();
        request.headers_mut().insert(name, bytes);
        assert!(site.send(request).status.as_u16() < 500, "{name}");
    }
    stock.assert_consistent();
}
