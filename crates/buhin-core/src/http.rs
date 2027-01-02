//! What every HTTP client of this crate shares: the agent, the rules for a base URL and the
//! meaning of transport errors. The messages that name the other side belong to the client.

use std::io;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::unversioned::resolver::DefaultResolver;
use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, DefaultConnector, NextTimeout, Transport,
};
use ureq::{Agent, Proxy, Timeout};

use crate::error::{Error, UnavailableReason};
use crate::validate;

/// How long the parts of a request may take.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Timeouts {
    /// Until there is a connection.
    pub(crate) connect: Duration,
    /// The whole request.
    pub(crate) total: Option<Duration>,
    /// From the end of the request to the head of the answer, where `per_read` then does not hold:
    /// the other side works.
    pub(crate) answer: Option<Duration>,
    /// Each wait for bytes of the answer.
    pub(crate) per_read: Option<Duration>,
    /// Each wait until bytes of the request are taken.
    pub(crate) per_write: Option<Duration>,
}

/// An agent for requests to `base_url`, which [`check_base_url`] accepted.
///
/// It follows no redirect, gives every status as a response, and speaks plain HTTP only to this
/// machine, without a proxy. With `keep_connections`, later requests reuse a connection.
pub(crate) fn agent(base_url: &str, timeouts: Timeouts, keep_connections: bool) -> Agent {
    let tls = TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(RootCerts::PlatformVerifier)
        .unversioned_rustls_crypto_provider(crypto_provider())
        .build();

    let is_loopback = is_loopback_base_url(base_url);
    let proxy = if is_loopback {
        None
    } else {
        Proxy::try_from_env()
    };

    let mut builder = Agent::config_builder()
        .tls_config(tls)
        .proxy(proxy)
        .https_only(!is_loopback)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .user_agent(format!("buhin/{}", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Some(timeouts.connect))
        .timeout_global(timeouts.total)
        .timeout_recv_response(timeouts.answer)
        .timeout_per_read(timeouts.per_read)
        .timeout_per_write(timeouts.per_write);
    if !keep_connections {
        builder = builder.max_idle_connections(0);
    }
    let connector = DefaultConnector::new().chain(PatientConnector);
    Agent::with_parts(builder.build(), connector, DefaultResolver::default())
}

/// Lifts the limit of each wait for bytes while the time for the answer runs. The HTTP library has
/// no setting for this.
#[derive(Debug)]
struct PatientConnector;

#[derive(Debug)]
struct Patient<T>(T);

impl<T: Transport> Connector<T> for PatientConnector {
    type Out = Patient<T>;

    fn connect(
        &self,
        _: &ConnectionDetails<'_>,
        chained: Option<T>,
    ) -> Result<Option<Self::Out>, ureq::Error> {
        Ok(chained.map(Patient))
    }
}

impl<T: Transport> Transport for Patient<T> {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.0.buffers()
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        self.0.transmit_output(amount, timeout)
    }

    fn await_input(&mut self, mut timeout: NextTimeout) -> Result<bool, ureq::Error> {
        if timeout.reason == Timeout::RecvResponse {
            timeout.per_read = None;
        }
        self.0.await_input(timeout)
    }

    fn is_open(&mut self) -> bool {
        self.0.is_open()
    }

    fn is_tls(&self) -> bool {
        self.0.is_tls()
    }
}

#[allow(
    deprecated,
    reason = "SERVER.md section 6.7 selects rustls with the ring provider to avoid aws-lc-rs"
)]
fn crypto_provider() -> Arc<rustls::crypto::CryptoProvider> {
    static PROVIDER: OnceLock<Arc<rustls::crypto::CryptoProvider>> = OnceLock::new();
    Arc::clone(PROVIDER.get_or_init(|| Arc::new(rustls::crypto::ring::default_provider())))
}

/// Why an address is not a base URL.
#[derive(Debug)]
pub(crate) enum BaseUrlError {
    /// It breaks a rule for every URL, which the error names.
    Url(Error),
    /// It has a query string or a fragment.
    QueryOrFragment,
    /// It is plain `http` to another machine.
    PlainHttp,
}

/// Checks a base URL and returns it without slashes at the end.
///
/// It is `https`, or `http` only for `localhost`, `127.0.0.1` and `[::1]`, and has no query string
/// or fragment. `field` is for the rules of every URL.
pub(crate) fn check_base_url(field: &str, raw: &str) -> Result<String, BaseUrlError> {
    validate::url(field, raw).map_err(BaseUrlError::Url)?;
    if raw.contains('?') || raw.contains('#') {
        return Err(BaseUrlError::QueryOrFragment);
    }
    let is_https = raw
        .split_once("://")
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("https"));
    if !is_https && !is_loopback_base_url(raw) {
        return Err(BaseUrlError::PlainHttp);
    }
    Ok(raw.trim_end_matches('/').to_owned())
}

/// Returns true when `base_url` targets a loopback host (`localhost`, `127.0.0.1`, `[::1]`).
pub(crate) fn is_loopback_base_url(base_url: &str) -> bool {
    base_url
        .split_once("://")
        .and_then(|(_, rest)| extract_host(rest))
        .is_some_and(is_loopback_host)
}

fn extract_host(after_scheme: &str) -> Option<&str> {
    let authority = after_scheme.split('/').next()?;
    if authority.is_empty() {
        return None;
    }
    if let Some(rest) = authority.strip_prefix('[') {
        let end = rest.find(']')?;
        authority.get(..=end + 1)
    } else {
        Some(authority.split(':').next().unwrap_or(authority))
    }
}

fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "[::1]"
}

/// Why a request got no answer: `Network`, `Timeout`, or `Response` for an unusable one.
pub(crate) fn transport_reason(error: &ureq::Error) -> UnavailableReason {
    match error {
        ureq::Error::Timeout(_) => UnavailableReason::Timeout,
        ureq::Error::Io(error) => read_reason(error),
        ureq::Error::HostNotFound
        | ureq::Error::ConnectionFailed
        | ureq::Error::Tls(_)
        | ureq::Error::ConnectProxyFailed(_) => UnavailableReason::Network,
        _ => UnavailableReason::Response,
    }
}

/// Why the body of an answer ended early: `Network` or `Timeout`.
pub(crate) fn read_reason(error: &io::Error) -> UnavailableReason {
    let is_timeout = matches!(
        error.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    ) || error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<ureq::Error>())
        .is_some_and(|error| matches!(error, ureq::Error::Timeout(_)));
    if is_timeout {
        UnavailableReason::Timeout
    } else {
        UnavailableReason::Network
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    /// The number of connections that two requests of one agent use.
    fn connections(keep_connections: bool) -> usize {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (mut connections, mut requests) = (0, 0);
            while requests < 2 {
                let (mut stream, _) = listener.accept().unwrap();
                connections += 1;
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                while requests < 2
                    && let Some(Ok(line)) = lines.next()
                {
                    if line.is_empty() {
                        requests += 1;
                        stream
                            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                            .unwrap();
                    }
                }
            }
            connections
        });
        let limit = Duration::from_secs(5);
        let timeouts = Timeouts {
            connect: limit,
            total: Some(limit),
            answer: None,
            per_read: None,
            per_write: None,
        };
        let agent = agent(&url, timeouts, keep_connections);
        for _ in 0..2 {
            let mut response = agent.get(&url).call().unwrap();
            assert_eq!(response.body_mut().read_to_string().unwrap(), "ok");
        }
        server.join().unwrap()
    }

    #[test]
    fn a_connection_is_reused_only_when_asked_for() {
        assert_eq!(connections(true), 1);
        assert_eq!(connections(false), 2);
    }

    /// Runs itself again with a proxy in the environment, which a test cannot change for itself.
    #[test]
    fn only_another_machine_needs_tls_and_gets_the_proxy() {
        const PROXY: &str = "ALL_PROXY";
        const MARK: &str = "BUHIN_TEST_WITH_PROXY";
        if std::env::var_os(MARK).is_none() {
            let test = "http::tests::only_another_machine_needs_tls_and_gets_the_proxy";
            let run = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", test])
                .env(PROXY, "http://proxy.example.com:3128")
                .env_remove("NO_PROXY")
                .env_remove("no_proxy")
                .env(MARK, "1")
                .output()
                .unwrap();
            let output = String::from_utf8_lossy(&run.stdout);
            assert!(
                run.status.success() && output.contains("1 passed"),
                "{output}"
            );
            return;
        }
        let seconds = Duration::from_secs;
        let timeouts = Timeouts {
            connect: seconds(1),
            total: Some(seconds(2)),
            answer: Some(seconds(5)),
            per_read: Some(seconds(3)),
            per_write: Some(seconds(4)),
        };
        for (url, is_other) in [
            ("https://buhin.example.com", true),
            ("http://127.0.0.1:7341", false),
            ("http://localhost:7341", false),
            ("http://[::1]:7341", false),
        ] {
            let agent = agent(url, timeouts, true);
            let config = agent.config();
            assert_eq!(config.https_only(), is_other, "{url}");
            assert_eq!(config.proxy().is_some(), is_other, "{url}");
            // A redirect is an answer, and nothing is sent to where it points.
            assert_eq!(config.max_redirects(), 0);
            assert!(!config.max_redirects_will_error());
            let set = config.timeouts();
            assert_eq!(set.connect, Some(seconds(1)));
            assert_eq!(set.global, Some(seconds(2)));
            assert_eq!(set.recv_response, Some(seconds(5)));
            assert_eq!(config.timeout_per_read(), Some(seconds(3)));
            assert_eq!(config.timeout_per_write(), Some(seconds(4)));
        }
        let agent = agent("https://buhin.example.com", timeouts, true);
        let refused = agent.get("http://buhin.example.com").call().unwrap_err();
        assert!(matches!(refused, ureq::Error::RequireHttpsOnly(_)));
    }

    #[test]
    fn a_wait_for_the_answer_is_longer_than_one_within_it() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let limit = Some(Duration::from_secs(10));
            stream.set_read_timeout(limit).unwrap();
            let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
            while !lines.next().unwrap().unwrap().is_empty() {}
            thread::sleep(Duration::from_millis(1500));
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\no")
                .unwrap();
            // Until the client gives up. If it does not, the end of the connection is another error.
            let _ = lines.next();
        });
        let timeouts = Timeouts {
            connect: Duration::from_secs(10),
            total: None,
            answer: Some(Duration::from_secs(60)),
            per_read: Some(Duration::from_millis(500)),
            per_write: None,
        };
        let mut response = agent(&url, timeouts, false).get(&url).call().unwrap();
        let error = response.body_mut().read_to_string().unwrap_err();
        assert_eq!(transport_reason(&error), UnavailableReason::Timeout);
        drop(response);
        server.join().unwrap();
    }

    #[test]
    fn transport_errors_have_the_reason_a_caller_can_act_on() {
        let io = |kind: io::ErrorKind| ureq::Error::Io(kind.into());
        for (error, reason) in [
            (
                ureq::Error::Timeout(ureq::Timeout::Global),
                UnavailableReason::Timeout,
            ),
            (io(io::ErrorKind::TimedOut), UnavailableReason::Timeout),
            (io(io::ErrorKind::WouldBlock), UnavailableReason::Timeout),
            (
                ureq::Error::Io(io::Error::other(ureq::Error::Timeout(
                    ureq::Timeout::PerRead,
                ))),
                UnavailableReason::Timeout,
            ),
            (
                io(io::ErrorKind::ConnectionReset),
                UnavailableReason::Network,
            ),
            (ureq::Error::HostNotFound, UnavailableReason::Network),
            (ureq::Error::ConnectionFailed, UnavailableReason::Network),
            (ureq::Error::Tls("t"), UnavailableReason::Network),
            (ureq::Error::TooManyRedirects, UnavailableReason::Response),
            (ureq::Error::RedirectFailed, UnavailableReason::Response),
            (ureq::Error::BodyStalled, UnavailableReason::Response),
        ] {
            assert_eq!(transport_reason(&error), reason, "{error}");
        }
    }
}
