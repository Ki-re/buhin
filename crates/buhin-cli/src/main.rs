//! The `buhin` binary: the command line, batch mode and MCP server of Dodai over the operations of
//! Buhin, with a web server and the store of another machine.

mod guide;
#[cfg(feature = "web")]
mod serve;

use std::ffi::OsString;
use std::process::ExitCode;

use buhin_core::home::PLACE;
use buhin_core::op::{CallMeta, Operation};
use buhin_core::remote::Remote;
use buhin_core::{Env, Error, Result};
use dodai::cli::{Calls, Product, RemoteStore};
use serde_json::Value;

static PRODUCT: Product<Env> = Product {
    name: "buhin",
    version: env!("CARGO_PKG_VERSION"),
    about: "An inventory of electronic components for AI agents",
    place: PLACE,
    actor_variable: "BUHIN_ACTOR",
    instructions: guide::INSTRUCTIONS,
    guide: guide::GUIDE,
    registry: buhin_core::ops::registry,
    open: buhin_core::open,
    files: buhin_core::files,
    commands: &[
        #[cfg(feature = "web")]
        serve::COMMAND,
    ],
    remote: Some(RemoteStore {
        variable: "BUHIN_URL",
        offers: Remote::offers,
        open: |url| {
            let token = token(None, std::env::var_os("BUHIN_TOKEN"))?;
            Ok(Box::new(Client(Remote::new(url, token.as_deref(), None)?)))
        },
    }),
};

fn main() -> ExitCode {
    dodai::cli::main(&PRODUCT)
}

/// The store of a `buhin serve`.
struct Client(Remote);

impl Calls<Env> for Client {
    fn call(&self, operation: &Operation<Env>, input: &Value, meta: &CallMeta) -> Result<Value> {
        self.0.call(operation, input, meta)
    }
}

/// The `--token` flag, else `BUHIN_TOKEN`. An empty environment variable counts as not given; an
/// explicit flag is kept verbatim so that an empty `--token` is refused.
fn token(explicit: Option<String>, variable: Option<OsString>) -> Result<Option<String>> {
    if explicit.is_some() {
        return Ok(explicit);
    }
    let variable = variable.filter(|value| !value.is_empty());
    variable
        .map(OsString::into_string)
        .transpose()
        .map_err(|_| {
            Error::invalid_input(
                "token",
                "BUHIN_TOKEN must be printable ASCII characters without spaces",
            )
            .with_hint("Generate a random one, for example with `openssl rand -hex 32`.")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_word_of_the_command_line_has_one_meaning() {
        assert_eq!(dodai::testkit::repeated_words(&PRODUCT), [""; 0]);
    }

    #[test]
    fn explicit_token_wins_over_env_and_empty_env_is_ignored() {
        let text = |text: &str| Some(text.to_owned());
        let variable = || Some(OsString::from("env-token"));
        for (flag, variable, expected) in [
            (text("flag-token"), variable(), text("flag-token")),
            (None, variable(), text("env-token")),
            (None, Some(OsString::new()), None),
            (None, None, None),
            (text(""), None, text("")),
        ] {
            assert_eq!(token(flag, variable).unwrap(), expected);
        }

        #[cfg(unix)]
        {
            let broken = std::os::unix::ffi::OsStringExt::from_vec(vec![0xff]);
            let error = token(None, Some(broken)).unwrap_err();
            assert_eq!(error.code(), buhin_core::ErrorCode::INVALID_INPUT);
            assert_eq!(error.details()["field"], "token");
        }
    }
}
