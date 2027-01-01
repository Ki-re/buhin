//! `buhin serve` as a child process, and as the store of the commands of a test.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use buhin_core::testkit::TestHome;

/// Far more than a start takes.
pub const READY_DEADLINE: Duration = Duration::from_secs(30);
/// The token of the servers of `connect`.
pub const TOKEN: &str = "0123456789abcdef0123456789abcdef";

/// A running `buhin serve`. Dropping it stops exactly this process.
pub struct RunningServer {
    pub child: Child,
    pub address: String,
    /// The token that it printed.
    pub token: Option<String>,
}

impl RunningServer {
    /// Starts the command and waits until it listens. The error is what it printed.
    pub fn start(command: &mut Command) -> Result<Self, String> {
        let mut child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stderr = BufReader::new(child.stderr.take().unwrap());
        let (tx, rx) = channel();
        thread::spawn(move || {
            for line in stderr.lines() {
                match line {
                    Ok(line) => {
                        if tx.send(line).is_err() {
                            return;
                        }
                    }
                    Err(_) => return,
                }
            }
        });
        Self::wait_ready(child, rx)
    }

    fn wait_ready(mut child: Child, lines: Receiver<String>) -> Result<Self, String> {
        let deadline = Instant::now() + READY_DEADLINE;
        let mut address = None;
        let mut token = None;
        let mut seen = Vec::new();
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("server did not become ready; stderr: {seen:?}"));
            }
            match lines.recv_timeout(remaining) {
                Ok(line) => {
                    if let Some(url) = line.strip_prefix("Buhin is at ") {
                        address = Some(url.to_owned());
                    } else if let Some(secret) = line.strip_prefix("Access token: ") {
                        token = Some(secret.to_owned());
                    } else if line == "Press Ctrl-C to stop." {
                        return Ok(Self {
                            child,
                            address: address.expect("missing greeting URL"),
                            token,
                        });
                    }
                    seen.push(line);
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(seen.join("\n"));
                }
            }
        }
    }

    /// Stops it now.
    pub fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The servers that a test uses, by the directory of their store, and the directory where its
/// clients would have a local store.
struct Servers {
    running: HashMap<PathBuf, RunningServer>,
    local: TestHome,
}

thread_local! {
    // Every test has a thread of its own, so its servers stop when it ends.
    static SERVERS: RefCell<Servers> = RefCell::new(Servers {
        running: HashMap::new(),
        local: TestHome::new(),
    });
}

/// Starts a server on the store in `home`, unless this test has one.
pub fn serve(home: &Path) {
    SERVERS.with_borrow_mut(|servers| {
        servers.running.entry(home.to_owned()).or_insert_with(|| {
            let mut command = super::local(home);
            command.env("BUHIN_TOKEN", TOKEN);
            RunningServer::start(command.args(["serve", "--bind", "127.0.0.1:0"])).unwrap()
        });
    });
}

/// The binary as a client of the server on `home`. Its own store would be one that does not exist.
/// A directory that does not exist has no server: then nobody must be asked.
pub fn connect(home: &Path) -> Command {
    if home.exists() {
        serve(home);
    }
    SERVERS.with_borrow(|servers| {
        let mut command = super::local(&servers.local.home().root().join("none"));
        let address = servers.running.get(home).map(|server| &server.address);
        command
            .env(
                "BUHIN_URL",
                address.map_or("https://buhin.invalid", String::as_str),
            )
            .env("BUHIN_TOKEN", TOKEN);
        command
    })
}

/// Asserts that no client of this test made a local store.
#[track_caller]
pub fn assert_no_local_store() {
    SERVERS.with_borrow(|servers| {
        let local = servers.local.home().root();
        assert_eq!(std::fs::read_dir(local).unwrap().count(), 0);
    });
}
