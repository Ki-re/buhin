//! The flags of the command line. Operations have none of their own: they come from the registry.

use std::ffi::OsString;
use std::path::PathBuf;

use buhin_core::op::Operation;
use buhin_core::{Error, Result};
use clap::error::ErrorKind;
use clap::{Args, CommandFactory, FromArgMatches, Parser, Subcommand};

/// Flags accepted before and after the command.
#[derive(Debug, Default, Args)]
pub struct Global {
    /// Directory of a local store [default: the server BUHIN_URL, else BUHIN_HOME, else ~/.buhin]
    #[arg(long, value_name = "DIR", global = true)]
    pub home: Option<PathBuf>,
    /// Who makes the calls, recorded in the stock ledger [default: BUHIN_ACTOR]
    #[arg(long, value_name = "NAME", global = true)]
    actor: Option<String>,
}

impl Global {
    /// These flags, with those of `outer` where one is not given.
    pub fn or(self, outer: Self) -> Self {
        Self {
            home: self.home.or(outer.home),
            actor: self.actor.or(outer.actor),
        }
    }

    /// The flag, else the environment. An empty name counts as not given.
    pub fn actor(&self) -> Option<String> {
        let variable = || Some(std::env::var_os("BUHIN_ACTOR")?.to_string_lossy().into());
        let given = |name: &String| !name.is_empty();
        self.actor
            .clone()
            .filter(given)
            .or_else(variable)
            .filter(given)
    }
}

/// An inventory of electronic components for AI agents.
#[derive(Debug, Parser)]
#[command(
    name = "buhin",
    bin_name = "buhin",
    version,
    arg_required_else_help = false
)]
#[command(override_usage = "buhin [OPTIONS] <OPERATION> [KEY=VALUE]...\n       \
                            buhin [OPTIONS] <COMMAND>")]
#[command(
    after_help = "`buhin ops` lists the operations, `buhin <operation> --help` shows \
                        how to call one."
)]
pub struct Cli {
    #[command(flatten)]
    pub global: Global,
    #[command(subcommand)]
    pub command: Command,
}

/// The built-in commands; any other word is an operation.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// List the operations
    Ops,
    /// Print the input and output JSON Schema of an operation
    Schema {
        /// The operation
        op: String,
        /// Indent the JSON
        #[arg(long)]
        pretty: bool,
    },
    /// Read calls as JSON Lines from stdin and write their results as JSON Lines
    Batch,
    /// Serve the operations as MCP tools on stdin and stdout
    Mcp,
    /// Serve the web view and HTTP API
    #[cfg(feature = "web")]
    Serve {
        /// Address to listen on
        #[arg(long, value_name = "ADDR", default_value_t = buhin_web::Config::DEFAULT_BIND)]
        bind: std::net::SocketAddr,
        /// Address browsers use, such as https://buhin.example.com (required for non-loopback bind)
        #[arg(long, value_name = "ORIGIN")]
        public_origin: Option<String>,
        /// Access token [default: BUHIN_TOKEN]
        #[arg(long, value_name = "TOKEN")]
        token: Option<String>,
    },
    /// Print how an agent should use Buhin
    Guide,
    #[command(external_subcommand)]
    Op(Vec<OsString>),
}

/// The flags of one operation call.
#[derive(Debug, Parser)]
#[command(no_binary_name = true)]
pub struct OpArgs {
    #[command(flatten)]
    pub global: Global,
    /// Input fields; each wins over the same field of the JSON input
    #[arg(value_name = "KEY=VALUE")]
    pub fields: Vec<String>,
    /// The input as a JSON object; `-` reads it from stdin
    #[arg(long, value_name = "TEXT", conflicts_with = "json_file")]
    pub json: Option<String>,
    /// A file with the input as a JSON object
    #[arg(long, value_name = "FILE")]
    pub json_file: Option<PathBuf>,
    /// Identifies this request, so that a retry with the same key has no second effect
    #[arg(long, value_name = "KEY")]
    pub idempotency_key: Option<String>,
    /// Print this text field of the result instead of JSON
    #[arg(long, value_name = "FIELD")]
    pub raw: Option<String>,
    /// Write the output to this file instead of stdout
    #[arg(long, value_name = "FILE")]
    pub out: Option<PathBuf>,
    /// Let --out replace an existing file
    #[arg(long, requires = "out")]
    pub force: bool,
    /// Indent the JSON
    #[arg(long)]
    pub pretty: bool,
}

/// The parser of a call of `operation`.
pub fn op_command(operation: &Operation) -> clap::Command {
    let name = operation.name;
    OpArgs::command()
        .bin_name(format!("buhin {name}"))
        .about(operation.description)
        .after_help(format!("`buhin schema {name}` prints the input fields."))
}

/// Parses the arguments. `None` means that help or the version was asked for and printed.
pub fn parse<T: FromArgMatches>(
    mut command: clap::Command,
    argv: impl IntoIterator<Item = OsString>,
) -> Result<Option<T>> {
    let parsed = command
        .try_get_matches_from_mut(argv)
        .and_then(|matches| T::from_arg_matches(&matches));
    let error = match parsed {
        Ok(args) => return Ok(Some(args)),
        Err(error) => error,
    };
    if matches!(
        error.kind(),
        ErrorKind::DisplayHelp | ErrorKind::DisplayVersion
    ) {
        return error
            .print()
            .map(|()| None)
            .map_err(|error| Error::io(format!("cannot write to stdout: {error}")));
    }
    let text = error.render().to_string();
    let text = text.strip_prefix("error: ").unwrap_or(&text);
    let message = text.split("\n\nUsage:").next().unwrap_or(text).trim();
    // Any other unknown word is taken as an operation, so this comes from `buhin help <word>`.
    let hint = if error.kind() == ErrorKind::InvalidSubcommand {
        "Run `buhin <operation> --help` for one operation, `buhin ops` for the list.".to_owned()
    } else {
        let command = command.get_bin_name().unwrap_or("buhin");
        format!("Run `{command} --help` for the accepted arguments.")
    };
    Err(Error::invalid_input("arguments", message).with_hint(hint))
}

/// The `--token` flag, else `BUHIN_TOKEN`. An empty environment variable counts as not given; an
/// explicit flag is kept verbatim so that an empty `--token` is
/// refused.
pub fn resolve_token(
    explicit: Option<String>,
    variable: Option<OsString>,
) -> Result<Option<String>> {
    if let Some(token) = explicit {
        return Ok(Some(token));
    }
    match variable {
        None => Ok(None),
        Some(value) if value.is_empty() => Ok(None),
        Some(value) => value.into_string().map(Some).map_err(|_| {
            Error::invalid_input(
                "token",
                "BUHIN_TOKEN must be printable ASCII characters without spaces",
            )
            .with_hint("Generate a random one, for example with `openssl rand -hex 32`.")
        }),
    }
}

#[cfg(test)]
#[cfg(feature = "web")]
mod tests {
    use buhin_core::ErrorCode;

    use super::*;

    #[test]
    fn serve_defaults_to_loopback_without_origin_or_token() {
        let argv = [OsString::from("buhin"), OsString::from("serve")];
        let parsed = parse::<Cli>(Cli::command(), argv).unwrap().unwrap();
        match parsed.command {
            Command::Serve {
                bind,
                public_origin,
                token,
            } => {
                assert_eq!(bind, buhin_web::Config::DEFAULT_BIND);
                assert_eq!(bind.to_string(), "127.0.0.1:7341");
                assert_eq!(public_origin, None);
                assert_eq!(token, None);
            }
            other => panic!("expected serve, got {other:?}"),
        }
    }

    #[test]
    fn explicit_token_wins_over_env_and_empty_env_is_ignored() {
        let flag = Some("flag-token".to_owned());
        let env = Some(OsString::from("env-token"));
        assert_eq!(resolve_token(flag.clone(), env.clone()).unwrap(), flag);
        assert_eq!(
            resolve_token(None, env).unwrap(),
            Some("env-token".to_owned())
        );
        assert_eq!(resolve_token(None, Some(OsString::new())).unwrap(), None);
        assert_eq!(resolve_token(None, None).unwrap(), None);
        assert_eq!(
            resolve_token(Some(String::new()), None).unwrap(),
            Some(String::new())
        );

        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt;
            let non_utf8 = OsString::from_vec(vec![0xff]);
            let error = resolve_token(None, Some(non_utf8)).unwrap_err();
            assert_eq!(error.code(), ErrorCode::InvalidInput);
            assert_eq!(error.details()["field"], "token");
        }
        let _ = ErrorCode::InvalidInput;
    }
}
