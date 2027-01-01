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
use std::path::Path;
use std::process::ExitCode;

use buhin_core::home::Home;
use buhin_core::op::{CallMeta, OpKind};
use buhin_core::{Error, Result};
use clap::CommandFactory;
use serde_json::json;

use crate::args::{Cli, Command, Global, OpArgs};
use crate::output::{ascii_json, write_error, write_line};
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
        #[cfg(feature = "web")]
        Command::Serve {
            bind,
            public_origin,
            token,
        } => {
            let home = Home::resolve(global.home)?;
            let token = args::resolve_token(token, std::env::var_os("BUHIN_TOKEN"))?;
            return buhin_web::serve(&buhin_web::Config {
                home,
                bind,
                public_origin,
                token,
            });
        }
    };
    done.map_err(|error| Error::io(format!("cannot use stdin or stdout: {error}")))
}

/// Calls one operation. The input, `--raw` and the place of `--out` are checked before the
/// operation runs, so that a write does not commit with nowhere to put its result.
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
    // A relative path belongs to the working directory.
    let out = match &args.out {
        Some(path) => {
            Some(std::path::absolute(path).map_err(|error| write_error(Some(path), &error))?)
        }
        None => None,
    };

    let global = args.global.or(outer);
    let meta = CallMeta {
        actor: global.actor().unwrap_or_default(),
        idempotency_key: args.idempotency_key,
        stand_in: None,
    };
    let mut session = Session::new(global.home);
    session.open()?;
    let home = out.as_ref().map(|_| session.home()).transpose()?;
    let out = home.as_ref().zip(out.as_deref());
    let out = out.map(|(home, path)| (home, path, args.force));
    deliver(out, operation.kind != OpKind::Read, || {
        let result = session.call(operation.name, input, &meta)?;
        match &args.raw {
            Some(field) => output::raw(&result, field),
            None => Ok(ascii_json(&result, args.pretty)? + "\n"),
        }
    })
}

/// Prints the text that `produce` returns, or makes it the file of `--out`: the home, the path
/// and whether to replace a file.
fn deliver(
    out: Option<(&Home, &Path, bool)>,
    is_write: bool,
    produce: impl FnOnce() -> Result<String>,
) -> Result<()> {
    let mut is_done = false;
    let produce = || {
        let text = produce()?;
        is_done = true;
        Ok(text)
    };
    let delivered = match out {
        Some((home, path, force)) => buhin_core::write_out(home, path, force, |file| {
            file.write_all(produce()?.as_bytes())
                .map_err(|error| write_error(Some(path), &error))
        }),
        None => produce().and_then(|text| print(&text).map_err(|error| write_error(None, &error))),
    };
    delivered.map_err(|error| {
        if !(is_done && is_write) {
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

#[cfg(test)]
mod tests {
    use std::fs;

    use buhin_core::testkit::TestHome;

    use super::*;

    #[test]
    fn a_result_without_a_file_says_that_the_write_took_effect() {
        let (store, files) = (TestHome::new(), TestHome::new());
        let path = files.home().root().join("x.json");
        for (is_write, force) in [(true, false), (true, true), (false, false), (false, true)] {
            let out = Some((store.home(), path.as_path(), force));
            let error = deliver(out, is_write, || {
                // Another program takes the name while the operation runs.
                fs::create_dir(&path).unwrap();
                Ok("text".to_owned())
            })
            .unwrap_err();
            let hint = error.hint().unwrap();
            assert_eq!(hint.contains("did take effect"), is_write, "{hint}");
            // Only the directory: no temporary file is left.
            assert_eq!(fs::read_dir(files.home().root()).unwrap().count(), 1);
            fs::remove_dir(&path).unwrap();
        }
    }

    #[test]
    fn a_failed_operation_is_reported_as_it_is() {
        let (store, files) = (TestHome::new(), TestHome::new());
        let path = files.home().root().join("x.json");
        for out in [None, Some((store.home(), path.as_path(), false))] {
            let error = deliver(out, true, || Err(Error::busy())).unwrap_err();
            assert_eq!(error, Error::busy());
        }
        assert_eq!(fs::read_dir(files.home().root()).unwrap().count(), 0);
    }
}
