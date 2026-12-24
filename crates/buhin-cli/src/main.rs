//! The `buhin` binary: the command line, batch mode and MCP server over the operation registry.

mod args;
mod batch;
mod guide;
mod input;
mod mcp;
mod output;
mod session;

use std::ffi::OsString;
use std::io::{self, Write};
use std::process::ExitCode;

use buhin_core::op::{CallMeta, OpKind};
use buhin_core::{Error, Result};
use clap::CommandFactory;
use serde_json::json;

use crate::args::{Cli, Command, Global, OpArgs};
use crate::output::{OutFile, ascii_json, write_error, write_line};
use crate::session::Session;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // There is nowhere left to report a stderr that cannot be written.
            let _ = write_line(&mut io::stderr().lock(), &error);
            ExitCode::from(error.code().exit_code())
        }
    }
}

fn run() -> Result<()> {
    let Some(Cli { global, command }) = args::parse(Cli::command(), std::env::args_os())? else {
        return Ok(());
    };
    let done = match command {
        Command::Op(argv) => return call(global, argv),
        Command::Ops => print(&guide::operation_list()),
        Command::Guide => print(&guide::guide()),
        Command::Schema { op, pretty } => {
            let operation = session::operation(&op)?;
            let schemas = json!({
                "input": operation.input_schema,
                "output": operation.output_schema,
            });
            print(&(ascii_json(&schemas, pretty)? + "\n"))
        }
        Command::Batch => {
            let actor = global.actor().unwrap_or_default();
            let session = Session::new(global.home);
            batch::run(io::stdin().lock(), io::stdout().lock(), session, &actor)
        }
        Command::Mcp => {
            let actor = global.actor();
            let session = Session::new(global.home);
            mcp::serve(io::stdin().lock(), io::stdout().lock(), session, actor)
        }
    };
    done.map_err(|error| Error::io(format!("cannot use stdin or stdout: {error}")))
}

/// Calls one operation. Whatever can be checked is checked before the store is opened, so that a
/// write never commits with nowhere to put its result.
fn call(outer: Global, argv: Vec<OsString>) -> Result<()> {
    let mut argv = argv.into_iter();
    let name = argv.next().unwrap_or_default();
    let operation = session::operation(&name.to_string_lossy())?;
    let Some(args) = args::parse::<OpArgs>(args::op_command(operation), argv)? else {
        return Ok(());
    };
    if let Some(field) = &args.raw {
        output::check_raw(&operation.output_schema, field)?;
    }
    let input = input::read(&args, operation)?;
    let out = match &args.out {
        Some(path) => Some(OutFile::open(path, args.force)?),
        None => None,
    };

    let global = args.global.or(outer);
    let meta = CallMeta {
        actor: global.actor().unwrap_or_default(),
        idempotency_key: args.idempotency_key,
    };
    let result = match Session::new(global.home).call(operation.name, input, &meta) {
        Ok(result) => result,
        Err(error) => {
            if let Some(out) = out {
                out.discard();
            }
            return Err(error);
        }
    };

    let text = match &args.raw {
        Some(field) => output::raw(&result, field)?,
        None => ascii_json(&result, args.pretty)? + "\n",
    };
    let written = match out {
        Some(out) => out.finish(&text),
        None => print(&text),
    };
    written.map_err(|error| {
        let error = write_error(args.out.as_deref(), &error);
        if operation.kind == OpKind::Read {
            return error;
        }
        error.with_hint(
            "The operation did take effect. To get its result, repeat the same call with the same \
             idempotency_key; without one, read the current state instead of repeating it.",
        )
    })
}

fn print(text: &str) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    stdout.write_all(text.as_bytes())?;
    stdout.flush()
}
