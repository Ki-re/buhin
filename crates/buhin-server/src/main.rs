//! Command-line entry point for `buhin-server` (SERVER section 4.9).

use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use buhin_core::error::{Error, Result};
use buhin_core::registry::Scope;
use buhin_server::db::ServerDb;
use buhin_server::db::accounts;
use buhin_server::db::packages::{self, WithdrawActor};
use buhin_server::home::ServerHome;
use buhin_server::http;
use buhin_server::settings::{ServeArgs, Settings};
use clap::{Parser, Subcommand, ValueEnum};
use serde::Serialize;

#[derive(Debug, Parser)]
#[command(name = "buhin-server", version, about = "Buhin registry server")]
struct Cli {
    /// Server data directory (overrides BUHIN_SERVER_HOME).
    #[arg(long, global = true)]
    home: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Start the HTTP registry server.
    Serve(ServeArgs),
    /// Manage publisher and reader accounts.
    Account {
        #[command(subcommand)]
        action: AccountAction,
    },
    /// Manage API bearer tokens.
    Token {
        #[command(subcommand)]
        action: TokenAction,
    },
    /// Inspect or withdraw published packages.
    Package {
        #[command(subcommand)]
        action: PackageAction,
    },
}

#[derive(Debug, Subcommand)]
enum AccountAction {
    /// Create a new account.
    Add {
        /// Account name (1-64 lowercase ASCII letters, digits, single hyphens).
        name: String,
    },
    /// List all accounts and their storage usage.
    List,
    /// Remove an account, revoking its tokens and withdrawing its visible packages.
    Remove {
        /// Account name.
        name: String,
    },
}

#[derive(Debug, Subcommand)]
enum PackageAction {
    /// List published and withdrawn packages.
    List {
        /// Optional publisher account name filter.
        account: Option<String>,
    },
    /// Withdraw a package as operator.
    Remove {
        /// Package SHA-256 digest.
        digest: String,
    },
}

#[derive(Debug, Subcommand)]
enum TokenAction {
    /// Issue a new token for an account and print it once.
    Add {
        /// Account name.
        account: String,
        /// Token scope (`read` or `publish`).
        #[arg(long, value_enum)]
        scope: CliScope,
    },
    /// List tokens (never prints secrets).
    List {
        /// Optional account name filter.
        account: Option<String>,
    },
    /// Revoke a token by its numeric id.
    Revoke {
        /// Numeric token id.
        token_id: i64,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliScope {
    Read,
    Publish,
}

impl From<CliScope> for Scope {
    fn from(scope: CliScope) -> Self {
        match scope {
            CliScope::Read => Self::Read,
            CliScope::Publish => Self::Publish,
        }
    }
}

#[derive(Serialize)]
struct ListOutput<T> {
    items: Vec<T>,
    total: usize,
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            if matches!(
                error.kind(),
                clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion
            ) {
                let _ = error.print();
                return ExitCode::SUCCESS;
            }
            let err = Error::invalid_input("arguments", error.to_string().trim().to_owned());
            print_error(&err);
            return ExitCode::from(err.code().exit_code());
        }
    };

    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            print_error(&error);
            ExitCode::from(error.code().exit_code())
        }
    }
}

fn run(cli: Cli) -> Result<()> {
    let home = ServerHome::resolve(cli.home)?;
    match cli.command {
        Command::Serve(args) => {
            let settings = Settings::from_args(args)?;
            http::serve(home, settings)
        }
        Command::Account { action } => {
            let db = ServerDb::open(&home)?;
            match action {
                AccountAction::Add { name } => print_json(&accounts::add_account(&db, &name)?),
                AccountAction::List => {
                    let items = accounts::list_accounts(&db)?;
                    let total = items.len();
                    print_json(&ListOutput { items, total })
                }
                AccountAction::Remove { name } => {
                    print_json(&accounts::remove_account(&db, &home, &name)?)
                }
            }
        }
        Command::Token { action } => {
            let db = ServerDb::open(&home)?;
            match action {
                TokenAction::Add { account, scope } => {
                    print_json(&accounts::add_token(&db, &account, scope.into())?)
                }
                TokenAction::List { account } => {
                    let items = accounts::list_tokens(&db, account.as_deref())?;
                    let total = items.len();
                    print_json(&ListOutput { items, total })
                }
                TokenAction::Revoke { token_id } => {
                    print_json(&accounts::revoke_token(&db, token_id)?)
                }
            }
        }
        Command::Package { action } => {
            let db = ServerDb::open(&home)?;
            match action {
                PackageAction::List { account } => {
                    let items = packages::list_packages(&db, account.as_deref())?;
                    let total = items.len();
                    print_json(&ListOutput { items, total })
                }
                PackageAction::Remove { digest } => print_json(&packages::withdraw_package(
                    &db,
                    &home,
                    &digest,
                    WithdrawActor::Operator,
                )?),
            }
        }
    }
}

fn print_json(value: &impl Serialize) -> Result<()> {
    let line = ascii_json(value)?;
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "{line}")
        .and_then(|()| stdout.flush())
        .map_err(|error| Error::io(format!("cannot write to stdout: {error}")))
}

fn print_error(error: &Error) {
    if let Ok(line) = ascii_json(error) {
        let mut stderr = io::stderr().lock();
        let _ = writeln!(stderr, "{line}");
        let _ = stderr.flush();
    }
}

/// JSON with every non-ASCII character escaped as `\uXXXX` (matches `buhin-cli`).
fn ascii_json(value: &impl Serialize) -> Result<String> {
    let json = serde_json::to_string(value)
        .map_err(|error| Error::internal(format!("cannot serialize output as JSON: {error}")))?;
    let mut ascii = String::with_capacity(json.len());
    for character in json.chars() {
        if character.is_ascii() {
            ascii.push(character);
        } else {
            for unit in character.encode_utf16(&mut [0; 2]) {
                ascii.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    Ok(ascii)
}
