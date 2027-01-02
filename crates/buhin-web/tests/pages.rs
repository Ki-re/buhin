//! Login, error pages and what every page does.
#![cfg(test)]

mod support;

use std::time::Duration;

use axum::Router;
use axum::http::{Method, StatusCode};
use buhin_core::error::ConflictReason;
use buhin_core::home;
use buhin_core::id::PartId;
use buhin_core::{Error, validate};
use buhin_web::page::{Failure, get, html, post};
use maud::html as markup;

use support::check::{Page, assert_page_ok};
use support::http::{Answer, Reach, Site, TOKEN, answer};

const PART: &str = "/parts/0193f1c0-0000-7000-8000-000000000001";
const HOSTILE: &str = r#"<b title="x">&'"#;

#[track_caller]
fn assert_login_ok(answer: &Answer, path: &str) {
    assert_eq!(answer.header("content-type"), "text/html; charset=utf-8");
    assert_page_ok(&Page {
        login: true,
        ..Page::new(path, answer.text())
    });
    assert!(!answer.text().contains(TOKEN));
}

#[test]
fn the_login_page_follows_the_design() {
    let site = Site::reached(Reach::Public);
    let page = site.get("/login");
    assert_eq!(page.status, 200);
    assert_login_ok(&page, "/login");
    assert_eq!(page.texts("title"), ["Log in · Buhin"]);
    assert_eq!(page.texts("label"), ["Access token (required)"]);
    assert_eq!(
        page.texts(".field-hint"),
        ["buhin serve printed it when it started."]
    );
    assert_eq!(page.texts("button"), ["Log in"]);
    let csrf = page.hidden("csrf");

    let wrong = site.form_request("/login", &[("csrf", &csrf), ("token", &TOKEN[1..])]);
    let (wrong, time) = site.runtime.block_on(async {
        // The clock runs ahead whenever nothing else is left to do.
        tokio::time::pause();
        let before = tokio::time::Instant::now();
        let wrong = answer(site.router.clone(), wrong).await;
        (wrong, before.elapsed())
    });
    assert_eq!(time.as_secs(), 1);
    assert_eq!(wrong.status, 401);
    assert_login_ok(&wrong, "/login");
    let text = "this token is not valid. Copy it again from the output of buhin serve.";
    assert_eq!(wrong.texts(".field-error"), [format!("Error: {text}")]);
    assert_eq!(wrong.texts(".alert a"), [format!("Access token: {text}")]);
    assert_eq!(wrong.attribute(".alert a", "href"), "#login-token");

    // A login without the token of the form.
    for csrf in ["", "x"] {
        let old = site.post("/login", &[("csrf", csrf), ("token", TOKEN)]);
        assert_eq!(old.status, 403);
        assert_login_ok(&old, "/login");
        assert_eq!(old.header("set-cookie"), "");
        assert_ne!(old.hidden("csrf"), csrf);
    }
    let mut upload = site.form_request("/login", &[]);
    support::http::set(&mut upload, "content-type", "text/plain");
    assert_eq!(site.send(upload).status, 415);
}

#[test]
fn the_right_token_gives_a_cookie() {
    for (reach, attributes) in [
        (Reach::Public, "; HttpOnly; SameSite=Strict; Path=/; Secure"),
        (
            Reach::LoopbackWithToken,
            "; HttpOnly; SameSite=Strict; Path=/",
        ),
    ] {
        let site = Site::reached(reach);
        let csrf = site.get("/login").hidden("csrf");
        let pasted = format!(" {TOKEN}\n");
        let answer = site.post("/login", &[("csrf", &csrf), ("token", &pasted)]);
        assert_eq!(answer.status, 303);
        assert_eq!(answer.header("location"), "/");
        let cookie = answer.header("set-cookie");
        let (value, rest) = cookie.split_at(cookie.find(';').unwrap());
        assert_eq!(rest, attributes);
        assert!(value.starts_with("buhin_session="));
        assert!(!value.contains(TOKEN));
    }
}

#[test]
fn guessing_a_token_keeps_nobody_waiting() {
    let site = Site::reached(Reach::Public);
    let csrf = site.get("/login").hidden("csrf");
    let wrong = site.form_request("/login", &[("csrf", &csrf), ("token", "x")]);
    let page = site.request(Method::GET, "/login");
    site.runtime.block_on(async {
        tokio::time::pause();
        let before = tokio::time::Instant::now();
        let guess = tokio::spawn(answer(site.router.clone(), wrong));
        tokio::task::yield_now().await;
        let page = answer(site.router.clone(), page).await;
        assert_eq!(page.status, 200);
        assert!(!guess.is_finished());
        assert_eq!(before.elapsed(), Duration::ZERO);
        assert_eq!(guess.await.unwrap().status, 401);
    });
}

#[test]
fn a_login_is_short_and_arrives_soon() {
    let site = Site::reached(Reach::Public);
    let csrf = site.get("/login").hidden("csrf");
    // Each character takes three bytes in the body.
    for (length, status) in [(5_000, 401), (6_000, 413)] {
        let token = "x".repeat(length);
        let answer = site.post("/login", &[("csrf", &csrf), ("token", &token)]);
        assert_eq!(answer.status, status, "{length}");
    }
    let request = site.form_request("/login", &[]);
    let (answer, time) = site.send_and_stall(request, b"csrf=".to_vec());
    assert_eq!(answer.status, 408);
    assert_eq!(time.as_secs(), 60);
}

#[test]
fn without_a_token_there_is_no_login() {
    let site = Site::new();
    assert_eq!(site.get("/login").status, 404);
    assert_eq!(site.post("/login", &[("token", "x")]).status, 404);
}

/// Status, page header, summary, and the text and address of the only link-button.
#[track_caller]
fn assert_error_page(
    answer: &Answer,
    path: &str,
    status: u16,
    header: &str,
    summary: &str,
    button: (&str, &str),
) {
    assert_eq!(answer.status, status, "{path}");
    assert_page_ok(&Page::new(path, answer.text()));
    assert_eq!(answer.texts("h1"), [header]);
    assert_eq!(answer.texts("title"), [format!("Error: {header} · Buhin")]);
    assert_eq!(answer.texts(".alert-title"), [format!("Error: {summary}")]);
    assert_eq!(answer.texts(".alert li"), [""; 0]);
    if button.0.is_empty() {
        assert_eq!(answer.texts("main a.button"), [""; 0]);
    } else {
        assert_eq!(answer.texts("main a.button"), [button.0]);
        assert_eq!(answer.attribute("main a.button", "href"), button.1);
    }
}

/// A server whose pages at `path` fail in this way.
fn failing(path: &str, error: &Error) -> Site {
    let (of_page, of_form, of_again) = (error.clone(), error.clone(), error.clone());
    let fail = move |_: &_, _: &_| Err(of_form.clone().into());
    let again = move |_: &_, _: &_, _: &_| Err(of_again.clone().into());
    Site::with(Router::new().route(
        path,
        get(move |_| Err(of_page.clone().into())).merge(post(fail, again)),
    ))
}

#[test]
fn every_error_page_follows_the_design() {
    let dashboard = ("Open dashboard", "/");
    let site = Site::new();
    let nowhere = "there is no page at this address.";
    let answer = site.get("/nowhere");
    assert_error_page(
        &answer,
        "/nowhere",
        404,
        "Page not found",
        nowhere,
        dashboard,
    );
    let answer = site.post("/static/logo.svg", &[]);
    assert_eq!(answer.header("allow"), "GET,HEAD");
    assert_error_page(&answer, "/x", 405, "Page not found", nowhere, dashboard);

    let mut foreign = site.request(Method::GET, "/parts");
    support::http::set(&mut foreign, "host", "evil.example");
    let answer = site.send(foreign);
    let refused = "Buhin did not accept this request.";
    assert_error_page(&answer, "/parts", 403, "Request refused", refused, ("", ""));
    assert_eq!(
        answer.texts(".sentence"),
        ["Open Buhin at the address that buhin serve printed."]
    );

    let offer = format!("{PART}/offers/x");
    let file = format!("{PART}/attachments/x");
    let line = format!("/projects/lamp/bom/{}", &PART["/parts/".len()..]);
    for (kind, path, header, summary, button) in [
        (
            "part",
            PART,
            "Part not found",
            "there is no part at this address.",
            ("Show parts", "/parts"),
        ),
        (
            "offer",
            &offer,
            "Offer not found",
            "this part has no such offer. It may have been removed.",
            ("Open part", PART),
        ),
        (
            "attachment",
            &file,
            "File not found",
            "this part has no such file. It may have been removed.",
            ("Open part", PART),
        ),
        (
            "project",
            "/projects/lamp",
            "Project not found",
            "there is no project at this address. Its slug may have changed.",
            ("Show projects", "/projects"),
        ),
        (
            "bom_line",
            &line,
            "BOM line not found",
            "this BOM has no such line. It may have been removed.",
            ("Open project", "/projects/lamp"),
        ),
    ] {
        let site = failing(path, &Error::not_found(kind, "x"));
        assert_error_page(&site.get(path), path, 404, header, summary, button);
    }
}

#[test]
fn any_other_error_shows_its_message() {
    for (error, status) in [
        (Error::internal(HOSTILE), 500),
        (Error::store("corrupt", HOSTILE), 500),
        (
            Error::conflict(ConflictReason::FileExists.as_str(), HOSTILE),
            500,
        ),
        (Error::invalid_input("x", HOSTILE), 422),
    ] {
        let site = failing(PART, &error);
        let summary = format!("{HOSTILE}.");
        let page = site.get(PART);
        assert_error_page(
            &page,
            PART,
            status,
            "The page could not be loaded",
            &summary,
            ("Open dashboard", "/"),
        );
        let hostile = Page {
            hostile: true,
            ..Page::new(PART, page.text())
        };
        assert_page_ok(&hostile);
    }
    let busy = Error::busy();
    let message = format!("{}.", busy.message());
    let fields = [("csrf", ""), ("idempotency_key", "k")];
    for (path, button) in [
        (PART, ("Open part", PART)),
        ("/projects/lamp", ("Open project", "/projects/lamp")),
        ("/parts", ("Open dashboard", "/")),
    ] {
        let answer = failing(path, &busy).post(path, &fields);
        assert_error_page(&answer, path, 503, "Nothing was saved", &message, button);
    }
}

/// The message of an `io` error names a path of this machine, which a browser never gets.
#[test]
fn a_file_error_shows_no_path() {
    let says = "a file could not be read or written. Check the disk of the computer that runs \
                Buhin, then try again.";
    let site = failing(PART, &Error::io("cannot read `/secret/a.png`"));
    let fields = [("csrf", ""), ("idempotency_key", "k")];
    for (answer, title, button) in [
        (
            site.get(PART),
            "The page could not be loaded",
            ("Open dashboard", "/"),
        ),
        (
            site.post(PART, &fields),
            "Nothing was saved",
            ("Open part", PART),
        ),
    ] {
        assert_error_page(&answer, PART, 500, title, says, button);
        assert!(!answer.text().contains("secret"));
    }
}

#[test]
fn a_failure_that_no_page_explains_is_refused() {
    let refuse =
        |failure: Failure| Router::new().route("/parts", get(move |_| Err(failure.clone())));
    for (failure, status) in [
        (Failure::Csrf, 403),
        (Failure::TooLarge(1), 413),
        (Failure::Invalid(Vec::new()), 422),
    ] {
        assert_eq!(Site::with(refuse(failure)).get("/parts").status, status);
    }
}

#[test]
fn a_panic_is_an_error_page() {
    let site = Site::with(Router::new().route("/parts", get(|_| panic!("a bug"))));
    let answer = site.get("/parts");
    assert_error_page(
        &answer,
        "/parts",
        500,
        "The page could not be loaded",
        "the request stopped because of a bug.",
        ("Open dashboard", "/"),
    );
}

#[test]
fn a_store_that_cannot_be_opened_is_an_error_page() {
    let site = Site::with(Router::new().route("/parts", get(|_| unreachable!())));
    std::fs::write(home::database(site.home()), "This is not a database.").unwrap();
    assert_eq!(site.get("/parts").status, 500);
}

#[test]
fn a_page_reads_its_address() {
    let site = Site::with(Router::new().route(
        "/parts/{id}/offers/{offer_id}",
        get(|request| {
            let id: PartId = request.id("id", "part")?;
            let text = format!(
                "{id} {} {:?} {:?} [{}]",
                request.param("offer_id"),
                request.query().get("query"),
                request.query().optional("tag"),
                request.param("other"),
            );
            assert_eq!(request.submitted_key(), "");
            let key = request.new_key()?;
            assert!(validate::idempotency_key("key", &key).is_ok());
            assert_ne!(key, request.new_key()?);
            Ok(html(StatusCode::OK, markup! { p { (text) } }))
        }),
    ));
    let answer = site.get(&format!("{PART}/offers/a%20b?query=10k%20%C2%B5&tag="));
    let id = &PART["/parts/".len()..];
    assert_eq!(answer.texts("p"), [format!("{id} a b \"10k µ\" None []")]);
    let missing = site.get("/parts/x/offers/y");
    assert_eq!(missing.status, 404);
    assert_eq!(missing.texts("h1"), ["Part not found"]);
}

#[test]
fn a_form_is_read_up_to_the_limit() {
    let site = Site::with(Router::new().route(
        "/parts",
        post(
            |_, _| unreachable!("the CSRF token is wrong"),
            |_, values, _| {
                let length = values.get("notes").len().to_string();
                Ok(html(StatusCode::OK, markup! { p { (length) } }))
            },
        ),
    ));
    // Each character takes three bytes in the body.
    let send = |length: usize| {
        let notes = "x".repeat(length);
        site.post("/parts", &[("idempotency_key", "k"), ("notes", &notes)])
    };
    let answer = send(2 * 1024 * 1024);
    assert_eq!(answer.texts("p"), ["2097152"]);
    let too_large = send(3 * 1024 * 1024);
    assert_eq!(too_large.status, 413);
    assert_eq!(too_large.texts("h1"), ["Request refused"]);
    for (more, status) in [(999, 200), (1000, 413)] {
        let mut fields = vec![("idempotency_key", "k")];
        fields.resize(1 + more, ("a", ""));
        assert_eq!(site.post("/parts", &fields).status, status, "{more}");
    }
    let status = |media_type: &str, body: &'static [u8]| {
        let mut request = site.form_request("/parts", &[]);
        support::http::set(&mut request, "content-type", media_type);
        *request.body_mut() = body.into();
        site.send(request).status
    };
    assert_eq!(status("application/json", b"{}"), 415);
    assert_eq!(status("", b"idempotency_key=k"), 415);
    let form = "application/x-www-form-urlencoded";
    assert_eq!(status(form, b"idempotency_key=k&notes=%C3%B1"), 200);
    // What is no UTF-8 is replaced, and nothing stops.
    assert_eq!(status(form, b"idempotency_key=k&notes=%ff"), 200);
}
