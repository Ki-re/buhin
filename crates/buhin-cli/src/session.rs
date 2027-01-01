//! Looking up operations, and the store of the process: a local one or that of a server.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::PathBuf;

use buhin_core::home::Home;
use buhin_core::op::{CallMeta, Operation};
use buhin_core::remote::Remote;
use buhin_core::{Buhin, Error, Result};
use serde_json::Value;

use crate::args;

/// How many operations a hint names.
const MAX_SUGGESTIONS: usize = 3;
/// The share of letter pairs two names have in common before one is suggested for the other.
const MIN_SIMILARITY: f64 = 0.5;

/// The operation with this name; the error names the closest ones.
pub fn operation(name: &str) -> Result<&'static Operation> {
    let registry = Buhin::registry();
    registry.get(name).ok_or_else(|| {
        let closest = closest(name, registry.iter().map(|operation| operation.name));
        let hint = if closest.is_empty() {
            "Run `buhin ops` to list the operations.".to_owned()
        } else {
            format!(
                "Did you mean `{}`? Run `buhin ops` to list the operations.",
                closest.join("` or `")
            )
        };
        Error::unknown_op(name).with_hint(hint)
    })
}

/// The most similar names, best first. Comparing letter pairs also finds a name whose words were swapped.
fn closest<'a>(name: &str, known: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let pairs =
        |text: &str| -> BTreeSet<(char, char)> { text.chars().zip(text.chars().skip(1)).collect() };
    let wanted = pairs(name);
    let mut scored: Vec<(f64, &str)> = known
        .map(|known| {
            let pairs = pairs(known);
            let shared = pairs.intersection(&wanted).count();
            let similarity = 2.0 * shared as f64 / (pairs.len() + wanted.len()).max(1) as f64;
            (similarity, known)
        })
        .filter(|(similarity, _)| *similarity >= MIN_SIMILARITY)
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored.truncate(MAX_SUGGESTIONS);
    scored.into_iter().map(|(_, name)| name).collect()
}

/// Where the store of this process is.
#[derive(Debug, PartialEq, Eq)]
enum Place {
    /// In this directory, else in the default one.
    Local(Option<PathBuf>),
    /// Behind the `buhin serve` with this address.
    Remote(String),
}

impl Place {
    /// `--home`, else `BUHIN_URL`, else what `Home::resolve` chooses. An empty variable counts as
    /// not given.
    fn choose(home: Option<PathBuf>, url: Option<OsString>) -> Self {
        match (home, url.filter(|url| !url.is_empty())) {
            (None, Some(url)) => Self::Remote(url.to_string_lossy().into_owned()),
            (home, _) => Self::Local(home),
        }
    }
}

#[derive(Debug)]
enum Store {
    Local(Buhin),
    Remote(Remote),
}

/// The store of the process. It is opened, and a local one created, by the first call of a known
/// operation. A remote one never opens a local one.
#[derive(Debug)]
pub struct Session {
    place: Place,
    open: Option<Store>,
}

impl Session {
    /// A session on this directory, else on the store that the environment names.
    pub fn new(home: Option<PathBuf>) -> Self {
        Self {
            place: Place::choose(home, std::env::var_os("BUHIN_URL")),
            open: None,
        }
    }

    /// Whether the store is that of a server.
    pub fn is_remote(&self) -> bool {
        matches!(self.place, Place::Remote(_))
    }

    /// Whether the store has this operation.
    pub fn offers(&self, operation: &Operation) -> bool {
        match self.place {
            Place::Local(_) => true,
            Place::Remote(_) => Remote::offers(operation),
        }
    }

    /// The directory that `--out` must not write into: that of the local store, in use or not.
    pub fn home(&self) -> Result<Home> {
        Home::resolve(match &self.place {
            Place::Local(home) => home.clone(),
            Place::Remote(_) => None,
        })
    }

    /// Opens the store, unless it is open. For a remote one this only checks the settings.
    pub fn open(&mut self) -> Result<()> {
        self.store().map(drop)
    }

    /// Calls an operation. A store that failed to open is tried again by the next call.
    pub fn call(&mut self, name: &str, input: Value, meta: &CallMeta) -> Result<Value> {
        let operation = operation(name)?;
        match self.store()? {
            Store::Local(buhin) => buhin.call(operation.name, input, meta),
            Store::Remote(remote) => remote.call(operation, &input, meta),
        }
    }

    fn store(&mut self) -> Result<&Store> {
        let store = match self.open.take() {
            Some(store) => store,
            None => match &self.place {
                Place::Local(_) => Store::Local(Buhin::open(&self.home()?)?),
                Place::Remote(url) => {
                    let token = args::resolve_token(None, std::env::var_os("BUHIN_TOKEN"))?;
                    Store::Remote(Remote::new(url, token.as_deref())?)
                }
            },
        };
        Ok(self.open.insert(store))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMES: [&str; 5] = [
        "part_get",
        "part_create",
        "stock_add",
        "stock_remove",
        "project_create",
    ];

    #[test]
    fn the_flag_wins_over_the_address_and_an_empty_address_is_none() {
        let url = "https://buhin.example.com";
        for (home, variable, expected) in [
            (None, None, Place::Local(None)),
            (None, Some(""), Place::Local(None)),
            (None, Some(url), Place::Remote(url.to_owned())),
            (Some("a"), None, Place::Local(Some("a".into()))),
            (Some("a"), Some(url), Place::Local(Some("a".into()))),
        ] {
            let chosen = Place::choose(home.map(PathBuf::from), variable.map(OsString::from));
            assert_eq!(chosen, expected, "{home:?} {variable:?}");
        }
    }

    #[test]
    fn suggests_the_closest_names_first() {
        for (typed, best) in [
            ("part_craete", "part_create"),
            ("create_part", "part_create"),
            ("stock-add", "stock_add"),
            ("partget", "part_get"),
        ] {
            assert_eq!(
                closest(typed, NAMES.into_iter()).first(),
                Some(&best),
                "{typed}"
            );
        }
    }

    #[test]
    fn suggests_nothing_for_an_unrelated_name() {
        for typed in ["", "x", "bom", "zzzzzz"] {
            assert!(closest(typed, NAMES.into_iter()).is_empty(), "{typed}");
        }
        let error = operation("zzzzzz").unwrap_err();
        assert_eq!(
            error.hint(),
            Some("Run `buhin ops` to list the operations.")
        );
    }
}
