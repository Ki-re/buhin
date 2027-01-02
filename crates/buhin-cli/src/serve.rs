//! `buhin serve`: the web view and HTTP API.

use std::net::SocketAddr;
use std::path::PathBuf;

use buhin_core::home::{Home, PLACE};
use buhin_core::{Error, Result};
use buhin_web::Config;
use clap::{ArgMatches, Args, FromArgMatches};
use dodai::cli::ProductCommand;

pub const COMMAND: ProductCommand = ProductCommand { command, run };

/// Serve the web view and HTTP API
#[derive(Debug, Args)]
struct ServeArgs {
    /// Address to listen on
    #[arg(long, value_name = "ADDR", default_value_t = Config::DEFAULT_BIND)]
    bind: SocketAddr,
    /// Address browsers use, such as https://buhin.example.com (required for non-loopback bind)
    #[arg(long, value_name = "ORIGIN")]
    public_origin: Option<String>,
    /// Access token [default: BUHIN_TOKEN]
    #[arg(long, value_name = "TOKEN")]
    token: Option<String>,
}

fn command() -> clap::Command {
    ServeArgs::augment_args(clap::Command::new("serve"))
}

fn run(matches: &ArgMatches, home: Option<PathBuf>) -> Result<()> {
    let args = ServeArgs::from_arg_matches(matches)
        .map_err(|_| Error::internal("the accepted arguments cannot be read"))?;
    buhin_web::serve(&Config {
        home: Home::resolve(home, PLACE)?,
        bind: args.bind,
        public_origin: args.public_origin,
        token: crate::token(args.token, std::env::var_os("BUHIN_TOKEN"))?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serve_defaults_to_loopback_without_origin_or_token() {
        let matches = command().try_get_matches_from(["serve"]).unwrap();
        let args = ServeArgs::from_arg_matches(&matches).unwrap();
        assert_eq!(args.bind, Config::DEFAULT_BIND);
        assert_eq!(args.bind.to_string(), "127.0.0.1:7341");
        assert_eq!((args.public_origin, args.token), (None, None));
    }
}
