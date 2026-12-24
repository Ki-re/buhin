//! The login page (DESIGN section 4.10). It exists only when the server needs a token.

use std::time::Duration;

use axum::Router;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::header::SET_COOKIE;
use axum::http::{HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::get;

use crate::app::{App, same_secret};
use crate::page::{has_csrf, html, read_form, see_other};
use crate::problem;
use crate::ui::alert::{Alert, alert};
use crate::ui::button::{Variant, button};
use crate::ui::code::code;
use crate::ui::controls::Control;
use crate::ui::form::{Field, Form, Prefix, Submit, field, form};
use crate::ui::join;
use crate::ui::link::link;
use crate::ui::page_header::{PageHeader, page_header};
use crate::ui::shell::{Frame, Shell, shell};

pub(crate) const PATH: &str = "/login";
pub(crate) const COOKIE_NAME: &str = "buhin_session";

/// Makes guessing slow. Other requests are answered in the meantime.
const DELAY: Duration = Duration::from_secs(1);

/// The form has two short fields, and everybody can send it.
const MAX_LOGIN_BODY: usize = 16 * 1024;

const TITLE: &str = "Log in";
const LABEL: &str = "Access token";

pub(crate) fn routes() -> Router<App> {
    let page = get(show).post(submit);
    Router::new().route(PATH, page.layer(DefaultBodyLimit::max(MAX_LOGIN_BODY)))
}

/// What is wrong with a login.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Problem {
    Csrf,
    Token,
}

async fn show(State(app): State<App>) -> Response {
    if app.token().is_none() {
        return problem::no_page(StatusCode::NOT_FOUND);
    }
    page(&app, StatusCode::OK, None)
}

async fn submit(State(app): State<App>, request: Request) -> Response {
    let Some(token) = app.token() else {
        return problem::no_page(StatusCode::NOT_FOUND);
    };
    let values = match read_form(request).await {
        Ok(values) => values,
        Err(status) => return problem::refused(status),
    };
    if !has_csrf(&values, app.login_csrf()) {
        return page(&app, StatusCode::FORBIDDEN, Some(Problem::Csrf));
    }
    if !same_secret(values.get("token").trim(), token) {
        tokio::time::sleep(DELAY).await;
        return page(&app, StatusCode::UNAUTHORIZED, Some(Problem::Token));
    }
    let secure = if app.is_https() { "; Secure" } else { "" };
    let cookie = format!(
        "{COOKIE_NAME}={}; HttpOnly; SameSite=Strict; Path=/{secure}",
        app.session()
    );
    let mut response = see_other(HeaderValue::from_static("/"));
    if let Ok(cookie) = HeaderValue::try_from(cookie) {
        response.headers_mut().insert(SET_COOKIE, cookie);
    }
    response
}

/// The page, also in the place of one that needs the token. The token is never shown again.
pub(crate) fn page(app: &App, status: StatusCode, problem: Option<Problem>) -> Response {
    let not_valid = join(&[
        &"this token is not valid. Copy it again from the output of ",
        &code("buhin serve"),
        &".",
    ]);
    let summary = problem.map(|problem| match problem {
        Problem::Csrf => {
            let title = "this form was open for too long and nothing was saved. Submit it again.";
            alert(Alert::Error, join(&[&title]), &[])
        }
        Problem::Token => {
            let href = format!("#{}", Prefix::Login.control_id("token"));
            let item = link(&href, join(&[&LABEL, &": ", &not_valid]));
            alert(Alert::Error, join(&[&"you are not logged in."]), &[item])
        }
    });
    let header = page_header(&PageHeader {
        title: join(&[&TITLE]),
        badges: &[],
        list_count: None,
        actions: &[],
    });
    let token = field(&Field {
        prefix: Prefix::Login,
        name: "token",
        label: LABEL,
        required: true,
        hint: Some(join(&[
            &code("buhin serve"),
            &" printed it when it started.",
        ])),
        stored: None,
        error: (problem == Some(Problem::Token)).then_some(not_valid),
        control: Control::Password,
    });
    let form = form(&Form {
        prefix: Prefix::Login,
        action: PATH,
        submit: Submit::Post {
            csrf: app.login_csrf(),
            idempotency_key: None,
        },
        hidden: &[],
        values: None,
        fields: &[token],
        actions: &[button(TITLE, Variant::Primary)],
    });
    let blocks: Vec<_> = summary.into_iter().chain([header, form]).collect();
    let frame = Shell {
        title: TITLE,
        error: problem.is_some(),
        frame: Frame::Login,
    };
    html(status, shell(&frame, &blocks))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::header::CONTENT_TYPE;
    use buhin_core::home::Home;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    use super::*;
    use crate::app::Config;

    #[test]
    fn the_login_has_a_csrf_token_of_its_own() {
        let config = Config {
            home: Home::resolve(Some("unused".into())).unwrap(),
            bind: Config::DEFAULT_BIND,
            public_origin: None,
            token: Some("0123456789abcdef0123456789abcdef".to_owned()),
        };
        let app = App::new(&config, config.bind).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        // The page, and the answer to a login with the token of the other forms.
        let login = format!("csrf={}&token={}", app.csrf(), app.token().unwrap());
        for (request, status) in [
            (Request::get(PATH).body(Body::empty()), StatusCode::OK),
            (
                Request::post(PATH)
                    .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .body(Body::from(login)),
                StatusCode::FORBIDDEN,
            ),
        ] {
            let routes = routes().with_state(app.clone());
            let answer = runtime.block_on(routes.oneshot(request.unwrap())).unwrap();
            assert_eq!(answer.status(), status);
            assert!(!answer.headers().contains_key(SET_COOKIE));
            let page = runtime
                .block_on(answer.into_body().collect())
                .unwrap()
                .to_bytes();
            let page = std::str::from_utf8(&page).unwrap();
            assert!(page.contains(app.login_csrf()));
            assert!(!page.contains(app.csrf()));
        }
    }
}
