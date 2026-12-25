//! What every request shares: the store, the addresses of the server and its secrets.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::http::uri::Authority;
use axum::middleware::from_fn_with_state;
use buhin_core::home::Home;
use buhin_core::{Error, Result, validate};
use tokio::task::spawn_blocking;

use crate::{api, assets, guard, login, pages};

/// The largest form body, and the largest sum of the texts of an upload form.
pub(crate) const MAX_BODY: usize = 8 * 1024 * 1024;

/// A token of hexadecimal digits has 128 bits from this length on.
const MIN_TOKEN: usize = 32;

/// How to serve a store.
// No `Debug`, which would print the token.
#[derive(Clone)]
pub struct Config {
    /// The store.
    pub home: Home,
    /// Where to listen.
    pub bind: SocketAddr,
    /// The address in the browser, such as `https://buhin.example.com`. Needed when `bind` is not
    /// a loopback address, and refused otherwise.
    pub public_origin: Option<String>,
    /// The access token. Without one, `bind` decides: a loopback address needs none, for any
    /// other a token is generated.
    pub token: Option<String>,
}

impl Config {
    /// `127.0.0.1:7341`
    pub const DEFAULT_BIND: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 7341);
}

/// The shared state. A clone is the same state.
#[derive(Clone)]
pub struct App(Arc<State>);

struct State {
    home: Home,
    /// The main one first.
    origins: Vec<Origin>,
    token: Option<String>,
    session: String,
    csrf: String,
    login_csrf: String,
}

impl App {
    /// Checks the configuration and makes new secrets. `bound` is the address that is in use,
    /// which has the real port when `config.bind` has port 0.
    pub fn new(config: &Config, bound: SocketAddr) -> Result<Self> {
        let loopback = is_loopback(bound.ip());
        let origins = match &config.public_origin {
            None if loopback => loopback_origins(bound),
            None => {
                return Err(Error::invalid_input(
                    "public_origin",
                    "an address that other machines can reach needs a public origin",
                )
                .with_hint(
                    "Give the address that browsers use, such as https://buhin.example.com, \
                     or bind to 127.0.0.1.",
                ));
            }
            Some(_) if loopback => {
                return Err(Error::invalid_input(
                    "public_origin",
                    "a loopback address has no public origin",
                )
                .with_hint("Leave the public origin out, or bind to another address."));
            }
            Some(origin) => vec![Origin::parse(origin)?],
        };
        let token = match &config.token {
            Some(token) => Some(check_token(token)?.to_owned()),
            None if loopback => None,
            None => Some(random_hex()?),
        };
        Ok(Self(Arc::new(State {
            home: config.home.clone(),
            origins,
            token,
            session: random_hex()?,
            csrf: random_hex()?,
            login_csrf: random_hex()?,
        })))
    }

    /// The access token, when one is needed.
    pub(crate) fn token(&self) -> Option<&str> {
        self.0.token.as_deref()
    }

    /// The address to open in a browser.
    pub(crate) fn address(&self) -> String {
        self.0.origins.first().map_or_else(String::new, |origin| {
            origin.scheme.to_owned() + &origin.host
        })
    }

    pub(crate) fn home(&self) -> &Home {
        &self.0.home
    }

    /// The origin whose host is the given `Host` header.
    pub(crate) fn origin_of(&self, host: &str) -> Option<&Origin> {
        self.0.origins.iter().find(|origin| origin.has_host(host))
    }

    /// Whether browsers reach the server through TLS.
    pub(crate) fn is_https(&self) -> bool {
        self.0.origins.iter().any(|origin| origin.scheme == HTTPS)
    }

    /// The cookie of a browser that sent the token. It is never the token itself.
    pub(crate) fn session(&self) -> &str {
        &self.0.session
    }

    /// The token in every form of a page.
    pub(crate) fn csrf(&self) -> &str {
        &self.0.csrf
    }

    /// The token in the login form. It differs from the others because everybody can read it.
    pub(crate) fn login_csrf(&self) -> &str {
        &self.0.login_csrf
    }
}

/// Exactly these two: a browser gives the rest of `127.0.0.0/8` no name that rule 1 allows.
fn is_loopback(ip: IpAddr) -> bool {
    ip == Ipv4Addr::LOCALHOST || ip == Ipv6Addr::LOCALHOST
}

const HTTP: &str = "http://";
const HTTPS: &str = "https://";

/// A scheme, up to the slashes, and a host with its port when that is not the default one.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Origin {
    scheme: &'static str,
    host: String,
}

impl Origin {
    fn new(scheme: &'static str, host: &str) -> Self {
        let host = without_default_port(scheme, host).to_ascii_lowercase();
        Self { scheme, host }
    }

    fn parse(text: &str) -> Result<Self> {
        let (scheme, host) = [HTTPS, HTTP]
            .iter()
            .find_map(|scheme| Some((*scheme, text.strip_prefix(*scheme)?)))
            .unwrap_or((HTTP, ""));
        let is_host = host
            .parse::<Authority>()
            .is_ok_and(|authority| !authority.host().is_empty() && !host.contains('@'));
        if !is_host {
            return Err(Error::invalid_input(
                "public_origin",
                "the public origin must be a scheme and a host",
            )
            .with_hint(
                "Write it like https://buhin.example.com, with a port if it has one and \
                 without a path or a slash at the end.",
            ));
        }
        Ok(Self::new(scheme, host))
    }

    fn has_host(&self, host: &str) -> bool {
        without_default_port(self.scheme, host).eq_ignore_ascii_case(&self.host)
    }

    /// Whether an `Origin` header names this origin.
    pub(crate) fn is(&self, header: &str) -> bool {
        header
            .strip_prefix(self.scheme)
            .is_some_and(|host| self.has_host(host))
    }
}

/// Browsers leave the default port of the scheme out.
fn without_default_port<'a>(scheme: &str, host: &'a str) -> &'a str {
    let port = if scheme == HTTPS { ":443" } else { ":80" };
    host.strip_suffix(port).unwrap_or(host)
}

/// The names of the machine itself, the one that `bound` uses first.
fn loopback_origins(bound: SocketAddr) -> Vec<Origin> {
    let port = bound.port();
    let mut hosts = ["127.0.0.1", "localhost", "[::1]"];
    if bound.is_ipv6() {
        hosts.reverse();
    }
    hosts
        .iter()
        .map(|host| Origin::new(HTTP, &format!("{host}:{port}")))
        .collect()
}

fn check_token(token: &str) -> Result<&str> {
    if token.len() < MIN_TOKEN || !token.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(Error::invalid_input(
            "token",
            format!(
                "the token must be at least {MIN_TOKEN} printable ASCII characters without spaces"
            ),
        )
        .with_hint("Generate a random one, for example with `openssl rand -hex 32`."));
    }
    Ok(token)
}

/// 256 random bits.
pub(crate) fn random_hex() -> Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes)
        .map_err(|error| Error::internal(format!("cannot get random numbers: {error}")))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Runs `work` where it may block. A panic in it is an error.
pub(crate) async fn blocking<T, E>(
    work: impl FnOnce() -> Result<T, E> + Send + 'static,
) -> Result<T, E>
where
    T: Send + 'static,
    E: From<Error> + Send + 'static,
{
    spawn_blocking(work)
        .await
        .unwrap_or_else(|_| Err(Error::internal("the request stopped because of a bug").into()))
}

/// Compares in a time that depends on the length only.
pub(crate) fn same_secret(given: &str, secret: &str) -> bool {
    let difference = given
        .bytes()
        .zip(secret.bytes())
        .fold(0, |difference, (a, b)| difference | (a ^ b));
    given.len() == secret.len() && std::hint::black_box(difference) == 0
}

/// Everything the server answers.
pub fn router(app: App) -> Router {
    protect(
        Router::new()
            .merge(api::routes())
            .merge(assets::routes())
            .merge(login::routes())
            .merge(pages::dashboard::routes())
            .merge(pages::parts::routes(validate::MAX_FILE_BYTES))
            .merge(pages::offers::routes())
            .merge(pages::projects::routes())
            .merge(pages::sharing::routes(validate::MAX_FILE_BYTES))
            .merge(pages::stock::routes())
            .merge(pages::suppliers::routes()),
        app,
    )
}

/// Puts the rules of ARCHITECTURE section 7 in front of `routes`, and answers every other
/// address.
pub fn protect(routes: Router<App>, app: App) -> Router {
    routes
        .fallback(guard::unknown_address)
        .method_not_allowed_fallback(guard::wrong_method)
        .layer(DefaultBodyLimit::max(MAX_BODY))
        // The last layer runs first, so it covers the answers of all the others.
        .layer(from_fn_with_state(app.clone(), guard::guard))
        .with_state(app)
}

#[cfg(test)]
mod tests {
    use buhin_core::ErrorCode;

    use super::*;

    fn app(bind: &str, public_origin: Option<&str>, token: Option<&str>) -> Result<App> {
        let bind = bind.parse().unwrap();
        let config = Config {
            home: Home::resolve(Some("unused".into())).unwrap(),
            bind,
            public_origin: public_origin.map(str::to_owned),
            token: token.map(str::to_owned),
        };
        App::new(&config, bind)
    }

    const TOKEN: &str = "0123456789abcdef0123456789ABCDEF";

    #[test]
    fn only_two_addresses_are_loopback() {
        for (ip, expected) in [
            ("127.0.0.1", true),
            ("::1", true),
            ("127.0.0.2", false),
            ("0.0.0.0", false),
            ("::", false),
            ("::ffff:127.0.0.1", false),
        ] {
            assert_eq!(is_loopback(ip.parse().unwrap()), expected, "{ip}");
        }
    }

    #[test]
    fn a_loopback_address_needs_nothing() {
        assert_eq!(Config::DEFAULT_BIND.to_string(), "127.0.0.1:7341");
        for (bind, address) in [
            ("127.0.0.1:7341", "http://127.0.0.1:7341"),
            ("[::1]:7341", "http://[::1]:7341"),
        ] {
            let app = app(bind, None, None).unwrap();
            assert_eq!(app.token(), None);
            assert_eq!(app.address(), address);
            assert!(!app.is_https());
        }
        let app = app("127.0.0.1:7341", None, Some(TOKEN)).unwrap();
        assert_eq!(app.token(), Some(TOKEN));
    }

    #[test]
    fn any_other_address_gets_a_token() {
        for bind in ["0.0.0.0:7341", "192.0.2.1:80", "127.0.0.2:80", "[::]:80"] {
            let app = app(bind, Some("https://buhin.example.com"), None).unwrap();
            assert_eq!(app.token().unwrap().len(), 64);
            assert_eq!(app.address(), "https://buhin.example.com");
            assert!(app.is_https());
        }
    }

    #[test]
    fn a_configuration_that_is_not_safe_is_refused() {
        let public = "0.0.0.0:7341";
        let origin = Some("https://buhin.example.com");
        for (bind, public_origin, token, field) in [
            (public, None, None, "public_origin"),
            (public, None, Some(TOKEN), "public_origin"),
            ("127.0.0.1:7341", origin, None, "public_origin"),
            (public, Some(""), None, "public_origin"),
            (public, Some("buhin.example.com"), None, "public_origin"),
            (public, Some("ftp://example.com"), None, "public_origin"),
            (public, Some("https://"), None, "public_origin"),
            (public, Some("https://example.com/"), None, "public_origin"),
            (
                public,
                Some("https://me@example.com"),
                None,
                "public_origin",
            ),
            (public, Some("https://a b"), None, "public_origin"),
            (public, origin, Some(""), "token"),
            (public, origin, Some(&TOKEN[1..]), "token"),
            (
                public,
                origin,
                Some("0123456789 0123456789 0123456789"),
                "token",
            ),
            (
                public,
                origin,
                Some("ñ123456789ñ0123456789ñ0123456789"),
                "token",
            ),
        ] {
            let error = app(bind, public_origin, token).err().unwrap();
            assert_eq!(error.code(), ErrorCode::InvalidInput);
            assert_eq!(error.details()["field"], field, "{public_origin:?}");
            assert!(error.hint().is_some());
        }
    }

    #[test]
    fn a_host_may_leave_out_the_default_port_only() {
        for (origin, host, same) in [
            ("https://a.example", "a.example", true),
            ("https://a.example", "A.Example:443", true),
            ("https://a.example:443", "a.example", true),
            ("https://a.example", "a.example:80", false),
            ("http://a.example", "a.example:80", true),
            ("http://a.example:8080", "a.example:8080", true),
            ("http://a.example:8080", "a.example", false),
            ("https://a.example", "b.example", false),
            ("https://a.example", "a.example.b.example", false),
            ("https://a.example", "", false),
        ] {
            let parsed = Origin::parse(origin).unwrap();
            assert_eq!(parsed.has_host(host), same, "{origin} {host}");
        }
        let origin = Origin::parse("https://a.example").unwrap();
        assert!(origin.is("https://a.example"));
        assert!(!origin.is("http://a.example"));
        assert!(!origin.is("null"));
    }

    #[test]
    fn every_process_has_its_own_secrets() {
        let one = app("127.0.0.1:1", None, Some(TOKEN)).unwrap();
        let two = app("127.0.0.1:1", None, Some(TOKEN)).unwrap();
        let secrets = [&one, &two].map(|app| [app.session(), app.csrf(), app.login_csrf(), TOKEN]);
        let mut secrets = secrets.concat();
        secrets.sort_unstable();
        secrets.dedup();
        assert_eq!(secrets.len(), 7);
    }

    #[test]
    fn secrets_are_equal_as_a_whole_only() {
        assert!(same_secret("abc", "abc"));
        for given in ["", "ab", "abcd", "abd", "xbc"] {
            assert!(!same_secret(given, "abc"), "{given}");
        }
    }
}
