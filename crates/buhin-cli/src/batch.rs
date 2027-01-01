//! `buhin batch`: one call per JSON line, each in its own transaction.

use std::io::{self, BufRead, Write};

use buhin_core::op::CallMeta;
use buhin_core::{Error, Result};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::output::write_line;
use crate::session::Session;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    op: String,
    #[serde(default)]
    input: Map<String, Value>,
    idempotency_key: Option<String>,
}

/// Answers every line of `input` with one line of `output`, in order.
pub fn run(
    mut input: impl BufRead,
    mut output: impl Write,
    mut session: Session,
    actor: &str,
) -> io::Result<()> {
    let mut line = Vec::new();
    while input.read_until(b'\n', &mut line)? > 0 {
        let answer = match call(&line, &mut session, actor) {
            Ok(result) => json!({"ok": true, "result": result}),
            Err(error) => json!({"ok": false, "error": error}),
        };
        write_line(&mut output, &answer)?;
        line.clear();
    }
    Ok(())
}

fn call(line: &[u8], session: &mut Session, actor: &str) -> Result<Value> {
    let request = parse(line).map_err(|error| {
        Error::invalid_input("line", format!("the line is not a request: {error}")).with_hint(
            "Send one JSON object per line: {\"op\": name, \"input\": object, \
             \"idempotency_key\": text}; the last two are optional.",
        )
    })?;
    let meta = CallMeta {
        actor: actor.to_owned(),
        idempotency_key: request.idempotency_key,
        stand_in: None,
    };
    session.call(&request.op, Value::Object(request.input), &meta)
}

fn parse(line: &[u8]) -> serde_json::Result<Request> {
    // Read directly, the struct would also accept an array of its fields.
    let fields: Map<String, Value> = serde_json::from_slice(line)?;
    serde_json::from_value(Value::Object(fields))
}
