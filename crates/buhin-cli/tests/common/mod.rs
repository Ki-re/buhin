//! Runs the real binary. Each test file uses only some of the helpers.
#![allow(dead_code, reason = "compiled once per test file")]

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use buhin_core::home::Home;
use buhin_core::testkit::{TestHome, assert_store_consistent};
use serde_json::{Value, json};

/// Far more than any answer takes, even on a machine that is busy with other work.
const DEADLINE: Duration = Duration::from_secs(120);

/// The binary on the store in `home`, with no actor in its environment.
pub fn buhin(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_buhin"));
    command
        .env("BUHIN_HOME", home)
        .env_remove("BUHIN_ACTOR")
        .stdin(Stdio::null());
    command
}

/// What a finished process left behind.
#[derive(Debug)]
pub struct Outcome {
    pub exit: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Outcome {
    /// The result of a successful call.
    #[track_caller]
    pub fn json(&self) -> Value {
        assert_eq!((self.exit, self.stderr.as_str()), (0, ""), "{self:?}");
        serde_json::from_str(&self.stdout).unwrap()
    }

    /// The error object of a failed call, which prints nothing else.
    #[track_caller]
    pub fn error(&self, exit: i32, code: &str) -> Value {
        assert_eq!((self.exit, self.stdout.as_str()), (exit, ""), "{self:?}");
        assert!(self.stderr.is_ascii());
        assert_eq!(self.stderr.lines().count(), 1, "{self:?}");
        let error: Value = serde_json::from_str(&self.stderr).unwrap();
        assert_eq!(error["code"], code, "{error}");
        assert!(error["message"].is_string() && error["retryable"].is_boolean());
        error
    }
}

/// Runs a command to its end.
pub fn finish(command: &mut Command) -> Outcome {
    let output = command.output().unwrap();
    Outcome {
        exit: output.status.code().unwrap(),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

/// Runs the binary with these arguments.
pub fn run(home: &Path, arguments: &[&str]) -> Outcome {
    finish(buhin(home).args(arguments))
}

/// Runs the binary with these arguments and this text on stdin.
pub fn run_with_stdin(home: &Path, arguments: &[&str], stdin: &[u8]) -> Outcome {
    // A file cannot fill up like a pipe, so nothing has to feed the process while it runs.
    let input = TestHome::new();
    let path = input.home().root().join("stdin");
    std::fs::write(&path, stdin).unwrap();
    let file = std::fs::File::open(&path).unwrap();
    finish(buhin(home).args(arguments).stdin(file))
}

/// Creates a part with stock and returns its id. The name is also the idempotency key.
pub fn add_part(home: &Path, name: &str, stock: i64) -> String {
    let arguments = [
        "part_create",
        &format!("name={name}"),
        "category=other",
        &format!("initial_stock={stock}"),
        "--idempotency-key",
        name,
    ];
    let part = run(home, &arguments).json()["part"].take();
    part["id"].as_str().unwrap().to_owned()
}

/// The stock on hand.
pub fn on_hand(home: &Path, part: &str) -> i64 {
    let output = run(home, &["part_get", &format!("part_id={part}")]).json();
    output["part"]["on_hand"].as_i64().unwrap()
}

/// How many parts the store has.
pub fn part_count(home: &Path) -> i64 {
    let output = run(home, &["store_info"]).json();
    output["counts"]["parts"].as_i64().unwrap()
}

/// Asserts that `store_check` finds nothing, through the binary and through the library.
#[track_caller]
pub fn assert_clean(home: &Home) {
    let report = run(home.root(), &["store_check", "verify_hashes=true"]).json();
    assert_eq!(report["ok"], true, "{report}");
    assert_store_consistent(home);
}

/// A running `buhin batch` or `buhin mcp`. Dropping it stops exactly this process.
pub struct Conversation {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
}

impl Conversation {
    /// Starts the command.
    pub fn start(command: &mut Command) -> Self {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let (sender, lines) = channel();
        thread::spawn(move || {
            for line in stdout.lines() {
                if sender.send(line.unwrap()).is_err() {
                    return;
                }
            }
        });
        Self {
            child,
            stdin,
            lines,
        }
    }

    /// Sends bytes as they are.
    pub fn send_bytes(&mut self, bytes: &[u8]) {
        let stdin = self.stdin.as_mut().unwrap();
        stdin.write_all(bytes).unwrap();
        stdin.flush().unwrap();
    }

    /// Sends one line of text.
    pub fn send_line(&mut self, line: &str) {
        self.send_bytes(format!("{line}\n").as_bytes());
    }

    /// Sends one message.
    pub fn send(&mut self, message: &Value) {
        self.send_line(&message.to_string());
    }

    /// The next line of output.
    #[track_caller]
    pub fn receive(&self) -> Value {
        let line = self.lines.recv_timeout(DEADLINE).unwrap();
        assert!(line.is_ascii(), "{line}");
        serde_json::from_str(&line).unwrap()
    }

    /// Sends a message and returns the answer.
    #[track_caller]
    pub fn ask(&mut self, message: &Value) -> Value {
        self.send(message);
        self.receive()
    }

    /// Closes stdin, waits for the process and asserts that it had nothing more to say.
    #[track_caller]
    pub fn close(mut self) -> ExitStatus {
        self.stdin = None;
        let started = Instant::now();
        let status = loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                break status;
            }
            assert!(started.elapsed() < DEADLINE, "the process does not exit");
            thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(self.lines.recv_timeout(DEADLINE).ok(), None);
        status
    }

    /// Kills the process and waits until it is gone.
    pub fn kill(mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        // Killing fails only when the process has ended, which is what is wanted.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Conversation {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The batch line of a call.
pub fn batch_line(op: &str, input: Value, key: &str) -> Value {
    json!({"op": op, "input": input, "idempotency_key": key})
}
