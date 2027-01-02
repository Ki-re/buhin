//! The server process.

use std::future::Future;
use std::time::Duration;

use buhin_core::{Error, Result};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::time::timeout;

use crate::app::{App, Config, router};
use crate::temp;

/// How long requests may take to finish after the end was asked for.
const GRACE: Duration = Duration::from_secs(10);

/// Serves the web view and the HTTP API until Ctrl-C. The address, and the token when this call
/// generated it, are printed to standard error.
pub fn serve(config: &Config) -> Result<()> {
    let print = |app: &App| eprintln!("{}", greeting(app, config));
    serve_until(config, print, async {
        if tokio::signal::ctrl_c().await.is_err() {
            // Without the signal, only the end of the process stops the server.
            std::future::pending::<()>().await;
        }
    })
}

/// What the user needs to open the web view. A token that was given is known already.
fn greeting(app: &App, config: &Config) -> String {
    let token = match (app.token(), &config.token) {
        (Some(token), None) => format!("Access token: {token}\n"),
        _ => String::new(),
    };
    format!(
        "Buhin is at {}\n{token}Press Ctrl-C to stop.",
        app.address()
    )
}

/// Calls `ready` when requests are accepted, and returns after `shutdown`.
fn serve_until(
    config: &Config,
    ready: impl FnOnce(&App),
    shutdown: impl Future<Output = ()>,
) -> Result<()> {
    // An unusable store is reported now and not by every request.
    buhin_core::open(&config.home)?;
    temp::sweep_stale(&config.home);
    // The store is synchronous, so the work is done by the pool for blocking calls.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| Error::io(format!("cannot start the server: {error}")))?;
    let result = runtime.block_on(async {
        let cannot_bind = |error| {
            Error::io(format!("cannot listen on {}: {error}", config.bind))
                .with_hint("Choose another address, or stop the program that uses this one.")
        };
        let listener = TcpListener::bind(config.bind).await.map_err(cannot_bind)?;
        let bound = listener.local_addr().map_err(cannot_bind)?;
        let app = App::new(config, bound)?;
        ready(&app);
        let (stop, stopped) = oneshot::channel::<()>();
        let server = axum::serve(listener, router(app)).with_graceful_shutdown(async {
            // An error means that `stop` was dropped, which is the signal.
            let _ = stopped.await;
        });
        let server = tokio::spawn(server.into_future());
        shutdown.await;
        drop(stop);
        // A connection that stays open does not keep the process alive.
        let _ = timeout(GRACE, server).await;
        Ok(())
    });
    runtime.shutdown_timeout(GRACE);
    result
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream};
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Instant, SystemTime};

    use buhin_core::testkit::TestHome;
    use buhin_core::{ErrorCode, home};

    use super::*;

    fn config(home: &TestHome, bind: SocketAddr) -> Config {
        Config {
            home: home.home().clone(),
            bind,
            public_origin: None,
            token: None,
        }
    }

    #[test]
    fn answers_a_socket_and_stops_when_told() {
        let home = TestHome::new();
        home.open();
        let left_behind = home::tmp(home.home()).join("upload-old");
        let file = std::fs::File::create(&left_behind).unwrap();
        let day_and_hour = Duration::from_secs(25 * 60 * 60);
        file.set_modified(SystemTime::now() - day_and_hour).unwrap();
        drop(file);
        let config = config(&home, "127.0.0.1:0".parse().unwrap());
        let (tell_address, address) = mpsc::channel();
        let (stop, stopped) = oneshot::channel::<()>();
        let server = thread::spawn(move || {
            let ready = |app: &App| tell_address.send(app.address()).unwrap();
            serve_until(&config, ready, async { stopped.await.unwrap() })
        });
        let address = address.recv().unwrap();
        assert!(!left_behind.exists());
        let host = address.strip_prefix("http://").unwrap();
        let mut connection = TcpStream::connect(host).unwrap();
        let body = r#"{"name":"Lamp"}"#;
        write!(
            connection,
            "POST /api/v1/ops/project_create HTTP/1.1\r\nHost: {host}\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut start = [0; 17];
        connection.read_exact(&mut start).unwrap();
        assert_eq!(&start, b"HTTP/1.1 200 OK\r\n");
        // The connection is still open.
        let before = Instant::now();
        stop.send(()).unwrap();
        server.join().unwrap().unwrap();
        assert!(before.elapsed() < GRACE);
        assert!(TcpStream::connect(host).is_err());
        buhin_core::testkit::assert_store_consistent(home.home());
    }

    #[test]
    fn the_greeting_has_a_token_only_when_nobody_knows_it() {
        let home = TestHome::new();
        let greet = |config: &Config| {
            let app = App::new(config, config.bind).unwrap();
            let token = app.token().unwrap_or_default().to_owned();
            (greeting(&app, config), token)
        };
        let mut config = config(&home, Config::DEFAULT_BIND);
        let (text, _) = greet(&config);
        let stop = "Press Ctrl-C to stop.";
        assert_eq!(text, format!("Buhin is at http://127.0.0.1:7341\n{stop}"));
        config.bind = "0.0.0.0:7341".parse().unwrap();
        config.public_origin = Some("https://buhin.example.com".to_owned());
        let start = "Buhin is at https://buhin.example.com";
        let (text, token) = greet(&config);
        assert_eq!(token.len(), 64);
        assert_eq!(text, format!("{start}\nAccess token: {token}\n{stop}"));
        config.token = Some("0123456789abcdef0123456789abcdef".to_owned());
        assert_eq!(greet(&config).0, format!("{start}\n{stop}"));
    }

    #[test]
    fn a_request_that_runs_at_the_stop_is_answered() {
        let home = TestHome::new();
        let config = config(&home, "127.0.0.1:0".parse().unwrap());
        let (tell_address, address) = mpsc::channel();
        let (stop, stopped) = oneshot::channel::<()>();
        let server = thread::spawn(move || {
            let ready = |app: &App| tell_address.send(app.address()).unwrap();
            serve_until(&config, ready, async { stopped.await.unwrap() })
        });
        let address = address.recv().unwrap();
        let host = address.strip_prefix("http://").unwrap();
        let mut connection = TcpStream::connect(host).unwrap();
        let body = r#"{"name":"Lamp"}"#;
        write!(
            connection,
            "POST /api/v1/ops/project_create HTTP/1.1\r\nHost: {host}\r\n\
             Content-Type: application/json\r\nExpect: 100-continue\r\n\
             Content-Length: {}\r\n\r\n",
            body.len()
        )
        .unwrap();
        let expect = |connection: &mut TcpStream, text: &str| {
            let mut start = vec![0; text.len()];
            connection.read_exact(&mut start).unwrap();
            assert_eq!(String::from_utf8(start).unwrap(), text);
        };
        // The request is being read from here on.
        expect(&mut connection, "HTTP/1.1 100 Continue\r\n\r\n");
        stop.send(()).unwrap();
        // The server knows of the stop when it accepts no connection.
        let asked = Instant::now();
        while TcpStream::connect(host).is_ok() {
            assert!(asked.elapsed() < GRACE, "it still accepts connections");
        }
        connection.write_all(body.as_bytes()).unwrap();
        expect(&mut connection, "HTTP/1.1 200 OK\r\n");
        server.join().unwrap().unwrap();
        buhin_core::testkit::assert_store_consistent(home.home());
    }

    #[test]
    fn reports_what_keeps_it_from_starting() {
        let home = TestHome::new();
        let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let config = config(&home, taken.local_addr().unwrap());
        let start = |config: &Config| {
            let ready = |_: &App| panic!("it must not start");
            serve_until(config, ready, async {}).unwrap_err()
        };
        let error = start(&config);
        assert_eq!(error.code(), ErrorCode::IO);
        assert!(error.hint().is_some());
        std::fs::write(home::database(home.home()), "This is not a database.").unwrap();
        assert_eq!(start(&config).code(), ErrorCode::STORE);
    }
}
