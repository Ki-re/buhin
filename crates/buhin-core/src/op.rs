//! Operations and the one way to call them (ARCHITECTURE section 5).

use std::path::{Path, PathBuf};

use rusqlite::{Connection, TransactionBehavior};
use schemars::JsonSchema;
use schemars::generate::{Contract, SchemaSettings};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use uuid::ContextV7;

use crate::buhin::Buhin;
use crate::error::{Error, Result};
use crate::home::Home;
use crate::id::Id;
use crate::store::blobs::BlobStore;
use crate::store::idempotency;
use crate::text::hex;
use crate::time::Timestamp;
use crate::validate;

const KEY_FIELD: &str = "idempotency_key";
const REPLAYED_FIELD: &str = "replayed";

/// Whether an operation changes the store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpKind {
    /// It changes nothing.
    Read,
    /// It changes the store, once per idempotency key.
    Write {
        /// Whether a key has to be given.
        idempotency: Idempotency,
    },
}

/// Whether a write needs an idempotency key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Idempotency {
    /// A key may be given.
    Optional,
    /// A key must be given.
    Required,
}

/// Whether an operation takes a path of the local file system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paths {
    /// It takes none, so it can be served over HTTP.
    None,
    /// It reads a file.
    Reads,
    /// It writes a file.
    Writes,
}

/// A capability of Buhin, offered with the same name and shape by every interface.
pub trait Op: 'static {
    /// `<group>_<verb>` in snake_case.
    const NAME: &'static str;
    /// Tells an agent what the operation does and when to use it.
    const DESCRIPTION: &'static str;
    /// Whether it changes the store.
    const KIND: OpKind;
    /// Whether it takes a local path.
    const PATHS: Paths;
    /// Whether it reaches another machine or manages which ones are reached. Such an operation is
    /// not served over HTTP.
    const NETWORK: bool = false;
    /// A struct with `deny_unknown_fields`.
    type Input: DeserializeOwned + Serialize + JsonSchema;
    /// A struct that can be read back from its own JSON.
    type Output: Serialize + DeserializeOwned + JsonSchema;
    /// What `prepare` hands to `run`.
    type Prepared: Default;

    /// Slow, lock-free work: hash files, write blobs and read archives for a write, and the
    /// network I/O of a read or a write. Must be idempotent. Runs before the transaction.
    fn prepare(_env: &Env, _input: &Self::Input) -> Result<Self::Prepared> {
        Ok(Self::Prepared::default())
    }

    /// The operation, inside exactly one transaction (deferred for `Read`,
    /// `BEGIN IMMEDIATE` for `Write`). Runs at most once per call.
    fn run(tx: &Tx<'_>, input: &Self::Input, prepared: Self::Prepared) -> Result<Self::Output>;
}

/// The files of the store, and the one that the call brings.
#[derive(Debug, Clone)]
pub struct Env {
    home: Home,
    blobs: BlobStore,
    stand_in: Option<PathBuf>,
}

impl Env {
    pub(crate) fn new(home: &Home) -> Self {
        Self {
            home: home.clone(),
            blobs: BlobStore::new(home),
            stand_in: None,
        }
    }

    /// The same files for a call with this stand-in.
    pub(crate) fn with_stand_in(&self, stand_in: Option<PathBuf>) -> Self {
        Self {
            stand_in,
            ..self.clone()
        }
    }

    /// The file to use instead of the path of the input. Only `ops/files.rs` asks for it.
    pub(crate) fn stand_in(&self) -> Option<&Path> {
        self.stand_in.as_deref()
    }

    /// The paths of the store.
    pub fn home(&self) -> &Home {
        &self.home
    }

    /// The attachment contents.
    pub fn blobs(&self) -> &BlobStore {
        &self.blobs
    }
}

/// The transaction an operation runs in.
#[derive(Debug)]
pub struct Tx<'a> {
    conn: &'a Connection,
    env: &'a Env,
    actor: &'a str,
    now: Timestamp,
    ids: ContextV7,
}

impl<'a> Tx<'a> {
    /// Wraps a transaction that has begun, so that the time is taken under its lock.
    pub(crate) fn new(conn: &'a Connection, env: &'a Env, actor: &'a str) -> Self {
        Self {
            conn,
            env,
            actor,
            now: Timestamp::now(),
            ids: ContextV7::new(),
        }
    }

    pub(crate) fn conn(&self) -> &Connection {
        self.conn
    }

    /// The time of the transaction.
    pub fn now(&self) -> Timestamp {
        self.now
    }

    /// Who makes the call; empty when not given.
    pub fn actor(&self) -> &str {
        self.actor
    }

    /// A new id with the time of the transaction. The ids of one transaction rise in the order
    /// they are made.
    pub fn new_id<T: Id>(&self) -> T {
        T::generate(self.now, &self.ids)
    }

    /// The files of the store.
    pub fn env(&self) -> &Env {
        self.env
    }
}

/// What a caller says about a call besides its input.
#[derive(Debug, Clone, Default)]
pub struct CallMeta {
    /// Who makes the call; recorded in the stock ledger.
    pub actor: String,
    /// The idempotency key of a write, unless the input has it. A read ignores it.
    pub idempotency_key: Option<String>,
    /// The file that an operation with a path reads or writes instead of the path of its input,
    /// which is then neither opened nor judged. An operation without a path refuses it.
    ///
    /// It is trusted: no rule for paths is applied to it, and a write replaces what is there. Only
    /// a transport sets it, to a file of its own, never to a path that came with a request.
    pub stand_in: Option<PathBuf>,
}

/// The outcome of a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply<T> {
    /// What the operation returned.
    pub output: T,
    /// Whether this is the remembered output of an earlier call with the same key.
    pub replayed: bool,
}

/// Every operation, in the order they are listed to callers.
#[derive(Debug)]
pub struct Registry {
    operations: Vec<Operation>,
}

impl Registry {
    pub(crate) fn new(operations: Vec<Operation>) -> Self {
        Self { operations }
    }

    /// Every operation.
    pub fn iter(&self) -> impl Iterator<Item = &Operation> {
        self.operations.iter()
    }

    /// The operation with this name.
    pub fn get(&self, name: &str) -> Option<&Operation> {
        self.iter().find(|operation| operation.name == name)
    }
}

/// An operation as interfaces see it.
#[derive(Debug, Clone)]
pub struct Operation {
    /// Its name.
    pub name: &'static str,
    /// What it does and when to use it.
    pub description: &'static str,
    /// Whether it changes the store.
    pub kind: OpKind,
    /// Whether it takes a local path.
    pub paths: Paths,
    /// Whether it reaches another machine or manages which ones are reached.
    pub network: bool,
    /// The JSON Schema of its input, with the idempotency key of a write.
    pub input_schema: Value,
    /// The JSON Schema of its output, with the replay marker of a write.
    pub output_schema: Value,
    call: fn(&Buhin, Value, &CallMeta) -> Result<Value>,
    #[cfg(test)]
    unreadable_outputs: Vec<String>,
}

impl Operation {
    pub(crate) fn of<O: Op>() -> Self {
        let mut input_schema = schema_of::<O::Input>(Contract::Deserialize);
        let mut output_schema = schema_of::<O::Output>(Contract::Serialize);
        if let OpKind::Write { idempotency } = O::KIND {
            let key = json!({
                "description": "Identifies this request. Repeat the call with the same key to \
                    retry it without repeating its effect; use a new key for every new request.",
                "type": "string",
                "minLength": 1,
                "maxLength": 128,
            });
            let is_required = idempotency == Idempotency::Required;
            add_property(&mut input_schema, KEY_FIELD, key, is_required);
            let replayed = json!({
                "description": "True when this is the result of an earlier call with the same \
                    idempotency_key and nothing was repeated.",
                "type": "boolean",
            });
            add_property(&mut output_schema, REPLAYED_FIELD, replayed, false);
        }
        Self {
            name: O::NAME,
            description: O::DESCRIPTION,
            kind: O::KIND,
            paths: O::PATHS,
            network: O::NETWORK,
            input_schema,
            output_schema,
            call: call::<O>,
            #[cfg(test)]
            unreadable_outputs: tests::unreadable::<O::Output>(),
        }
    }

    /// Calls the operation with a JSON input. `replayed: true` marks a remembered output.
    pub(crate) fn call(&self, buhin: &Buhin, input: Value, meta: &CallMeta) -> Result<Value> {
        (self.call)(buhin, input, meta)
    }
}

/// The schema of a type as it is read or written, with references inlined.
fn schema_of<T: JsonSchema>(contract: Contract) -> Value {
    let settings = SchemaSettings::draft2020_12().with(|settings| {
        settings.inline_subschemas = true;
        settings.contract = contract;
    });
    let generator = settings.into_generator();
    generator.into_root_schema_for::<T>().to_value()
}

fn add_property(schema: &mut Value, name: &str, property: Value, is_required: bool) {
    let Some(schema) = schema.as_object_mut() else {
        return;
    };
    let properties = schema.entry("properties").or_insert_with(|| json!({}));
    if let Some(properties) = properties.as_object_mut() {
        properties.insert(name.to_owned(), property);
    }
    if is_required {
        let required = schema.entry("required").or_insert_with(|| json!([]));
        if let Some(required) = required.as_array_mut() {
            required.push(name.into());
        }
    }
}

fn call<O: Op>(buhin: &Buhin, input: Value, meta: &CallMeta) -> Result<Value> {
    let Reply { output, replayed } = invoke::<O>(buhin, input, meta)?;
    let mut output = to_json(&output)?;
    if replayed && let Some(output) = output.as_object_mut() {
        output.insert(REPLAYED_FIELD.to_owned(), true.into());
    }
    Ok(output)
}

/// The remembered identity of a keyed write.
struct Request {
    key: String,
    hash: String,
}

/// Every call of every interface runs through here.
pub(crate) fn invoke<O: Op>(
    buhin: &Buhin,
    input: Value,
    meta: &CallMeta,
) -> Result<Reply<O::Output>> {
    validate::line("actor", &meta.actor)?;
    if meta.stand_in.is_some() && O::PATHS == Paths::None {
        return Err(Error::invalid_input(
            "file",
            format!("`{}` takes no file, but the call has one", O::NAME),
        )
        .with_hint("Send the call without a file."));
    }
    let Value::Object(mut fields) = input else {
        return Err(Error::invalid_input(
            "input",
            "the input must be a JSON object",
        ));
    };
    let (behavior, key) = match O::KIND {
        OpKind::Read => (TransactionBehavior::Deferred, None),
        OpKind::Write { idempotency } => {
            let key = take_key(&mut fields, meta)?;
            if key.is_none() && idempotency == Idempotency::Required {
                return Err(Error::idempotency_key_required(O::NAME));
            }
            (TransactionBehavior::Immediate, key)
        }
    };
    let input: O::Input = parse_input(fields)?;
    let request = match key {
        None => None,
        Some(key) => Some(Request {
            key,
            hash: request_hash(&input)?,
        }),
    };

    // A replay must not depend on what `prepare` needs, such as a file that is gone by now.
    if let Some(request) = &request
        && let Some(reply) = recorded::<O>(buhin, request, meta)?
    {
        return Ok(reply);
    }
    let env = buhin.env().with_stand_in(meta.stand_in.clone());
    let prepared = match O::prepare(&env, &input) {
        Ok(prepared) => prepared,
        // The same call may have committed meanwhile and its caller removed the file. An error of
        // this lookup replaces that of `prepare`.
        Err(error) => {
            return match &request {
                Some(request) => recorded::<O>(buhin, request, meta)?.ok_or(error),
                None => Err(error),
            };
        }
    };

    // Dropping the transaction on an error rolls everything back.
    let transaction = buhin.store().begin(behavior)?;
    let tx = Tx::new(&transaction, &env, &meta.actor);
    if let Some(request) = &request
        && let Some(reply) = replay::<O>(&tx, request)?
    {
        return Ok(reply);
    }
    let output = O::run(&tx, &input, prepared)?;
    if let Some(Request { key, hash }) = &request {
        idempotency::store(&tx, O::NAME, key, hash, &to_json(&output)?)?;
    }
    transaction.commit()?;
    Ok(Reply {
        output,
        replayed: false,
    })
}

/// The remembered reply to a request, read in a transaction of its own.
fn recorded<O: Op>(
    buhin: &Buhin,
    request: &Request,
    meta: &CallMeta,
) -> Result<Option<Reply<O::Output>>> {
    let transaction = buhin.store().begin(TransactionBehavior::Deferred)?;
    replay::<O>(&Tx::new(&transaction, buhin.env(), &meta.actor), request)
}

fn replay<O: Op>(tx: &Tx<'_>, request: &Request) -> Result<Option<Reply<O::Output>>> {
    let Some(response) = idempotency::lookup(tx, O::NAME, &request.key, &request.hash)? else {
        return Ok(None);
    };
    let output = serde_json::from_value(response).map_err(|error| {
        Error::internal(format!("cannot read a remembered response: {error}")).with_hint(
            "The original call did take effect. Do not repeat it with a new idempotency_key; \
             read the current state instead.",
        )
    })?;
    Ok(Some(Reply {
        output,
        replayed: true,
    }))
}

/// Takes the idempotency key out of the input, or from the call.
fn take_key(fields: &mut Map<String, Value>, meta: &CallMeta) -> Result<Option<String>> {
    let given = match fields.remove(KEY_FIELD) {
        None => None,
        Some(Value::String(key)) => Some(key),
        Some(_) => {
            return Err(Error::invalid_input(
                KEY_FIELD,
                format!("`{KEY_FIELD}` must be a string"),
            ));
        }
    };
    let key = match (given, meta.idempotency_key.clone()) {
        (Some(given), Some(of_call)) if given != of_call => {
            return Err(Error::invalid_input(
                KEY_FIELD,
                format!("the call and its input have a different `{KEY_FIELD}`"),
            )
            .with_hint("Send the key in one place."));
        }
        (given, of_call) => given.or(of_call),
    };
    if let Some(key) = &key {
        validate::idempotency_key(KEY_FIELD, key)?;
    }
    Ok(key)
}

fn parse_input<T: DeserializeOwned>(fields: Map<String, Value>) -> Result<T> {
    serde_path_to_error::deserialize(Value::Object(fields)).map_err(|error| {
        let path = error.path().to_string();
        let message = error.inner().to_string();
        // Serde reports a missing field at its parent; the root is written as a dot.
        let missing = message
            .strip_prefix("missing field `")
            .and_then(|rest| rest.strip_suffix('`'));
        let field = match (path.as_str(), missing) {
            (".", Some(name)) => name.to_owned(),
            (parent, Some(name)) => format!("{parent}.{name}"),
            _ => path,
        };
        Error::invalid_input(&field, format!("`{field}`: {message}"))
    })
}

/// The same for every way to write the same request: defaults are filled in and keys sorted.
///
/// Because the hash covers the filled-in defaults, a retry across an upgrade that adds an input
/// field is an `idempotency_conflict` by design.
fn request_hash(input: &impl Serialize) -> Result<String> {
    // `Value` keeps the keys of its objects sorted.
    let canonical = to_json(input)?.to_string();
    Ok(hex(&Sha256::digest(canonical)))
}

pub(crate) fn to_json(value: &impl Serialize) -> Result<Value> {
    serde_json::to_value(value)
        .map_err(|error| Error::internal(format!("cannot write a value as JSON: {error}")))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::HashSet;

    use serde::Deserialize;

    use super::*;
    use crate::error::ErrorCode;
    use crate::id::PartId;
    use crate::store::projects::find_project;
    use crate::testkit::{TestHome, add_project, assert_store_consistent, with_tx};

    thread_local! {
        static PREPARED: Cell<u32> = const { Cell::new(0) };
        static FAILS: Cell<bool> = const { Cell::new(false) };
        /// The next `prepare` calls the toy with these slugs on another handle, then fails.
        static OVERTAKEN_BY: Cell<Option<&'static [&'static str]>> = const { Cell::new(None) };
    }

    #[derive(Debug, Serialize, Deserialize, JsonSchema)]
    #[serde(deny_unknown_fields)]
    struct ToyInput {
        slug: String,
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
    struct ToyOutput {
        prepared: u32,
    }

    struct Toy;

    impl Op for Toy {
        const NAME: &'static str = "toy_add";
        const DESCRIPTION: &'static str = "";
        const KIND: OpKind = OpKind::Write {
            idempotency: Idempotency::Optional,
        };
        const PATHS: Paths = Paths::None;
        type Input = ToyInput;
        type Output = ToyOutput;
        type Prepared = u32;

        fn prepare(env: &Env, _: &ToyInput) -> Result<u32> {
            if let Some(slugs) = OVERTAKEN_BY.take() {
                let other = Buhin::open(env.home())?;
                for slug in slugs {
                    toy(&other, slug)?;
                }
                return Err(Error::io("the file is gone"));
            }
            // Nothing is locked yet, so another handle can write.
            let other = Buhin::open(env.home())?;
            drop(other.store().begin(TransactionBehavior::Immediate)?);
            PREPARED.set(PREPARED.get() + 1);
            Ok(PREPARED.get())
        }

        fn run(tx: &Tx<'_>, input: &ToyInput, prepared: u32) -> Result<ToyOutput> {
            add_project(tx, &input.slug);
            if FAILS.get() {
                return Err(Error::io("unplugged"));
            }
            Ok(ToyOutput { prepared })
        }
    }

    struct NetworkToy;

    impl Op for NetworkToy {
        const NAME: &'static str = "registry_toy";
        const DESCRIPTION: &'static str = "";
        const KIND: OpKind = OpKind::Read;
        const PATHS: Paths = Paths::None;
        const NETWORK: bool = true;
        type Input = ToyInput;
        type Output = ToyOutput;
        type Prepared = u32;

        fn run(_: &Tx<'_>, _: &ToyInput, prepared: u32) -> Result<ToyOutput> {
            Ok(ToyOutput { prepared })
        }
    }

    #[test]
    fn an_entry_says_whether_the_operation_uses_the_network() {
        assert!(Operation::of::<NetworkToy>().network);
        assert!(!Operation::of::<Toy>().network);
    }

    fn toy(buhin: &Buhin, slug: &str) -> Result<Reply<ToyOutput>> {
        let meta = CallMeta {
            idempotency_key: Some("k".to_owned()),
            ..CallMeta::default()
        };
        let slug = slug.to_owned();
        buhin.run::<Toy>(ToyInput { slug }, &meta)
    }

    #[test]
    fn ids_rise_within_a_transaction_and_differ_between_two() {
        let home = TestHome::new();
        let buhin = home.open();
        for now in ["2026-12-24T10:00:00.123Z", "1960-01-01T00:00:00Z"] {
            let ids_of_one = || {
                let mut ids = Vec::new();
                with_tx(&buhin, |tx| {
                    let tx = Tx {
                        now: now.parse().unwrap(),
                        ..Tx::new(tx.conn, tx.env, tx.actor)
                    };
                    ids.extend((0..10_000).map(|_| tx.new_id::<PartId>()));
                });
                ids
            };
            let (first, second) = (ids_of_one(), ids_of_one());
            assert!(first.is_sorted_by(|a, b| a < b));
            // Each transaction counts from its own random number, which is before the last 32 bits.
            let count = |id: PartId| id.to_string()[..28].to_owned();
            assert_ne!(count(first[0]), count(second[0]), "{now}");
            let distinct: HashSet<_> = first.iter().chain(&second).collect();
            assert_eq!(distinct.len(), 20_000);
        }
        assert_store_consistent(home.home());
    }

    #[test]
    fn a_replay_repeats_neither_prepare_nor_run() {
        let home = TestHome::new();
        let buhin = home.open();
        let first = toy(&buhin, "a").unwrap();
        assert!(!first.replayed);
        assert_eq!(first.output.prepared, 1);
        let second = toy(&buhin, "a").unwrap();
        assert!(second.replayed);
        assert_eq!(second.output, first.output);
        assert_eq!(PREPARED.get(), 1);
        assert_store_consistent(home.home());
    }

    #[test]
    fn an_unreadable_response_says_that_the_call_took_effect() {
        let home = TestHome::new();
        let buhin = home.open();
        toy(&buhin, "a").unwrap();
        with_tx(&buhin, |tx| {
            tx.conn()
                .execute("UPDATE idempotency SET response = '{}'", [])
                .unwrap();
        });
        let error = toy(&buhin, "a").unwrap_err();
        assert_eq!(error.code(), ErrorCode::Internal);
        assert!(error.hint().unwrap().contains("did take effect"));
        assert_store_consistent(home.home());
    }

    #[test]
    fn an_error_rolls_back_the_effect_and_the_key() {
        let home = TestHome::new();
        let buhin = home.open();
        FAILS.set(true);
        assert_eq!(toy(&buhin, "a").unwrap_err().code(), ErrorCode::Io);
        with_tx(&buhin, |tx| {
            assert_eq!(find_project(tx, "a").unwrap(), None);
        });
        FAILS.set(false);
        assert!(!toy(&buhin, "a").unwrap().replayed);
        assert_store_consistent(home.home());
    }

    fn project_count(buhin: &Buhin) -> i64 {
        let transaction = buhin.store().begin(TransactionBehavior::Deferred).unwrap();
        transaction
            .query_row("SELECT count(*) FROM projects", [], |row| row.get(0))
            .unwrap()
    }

    #[test]
    fn a_failed_prepare_returns_the_answer_recorded_meanwhile() {
        let home = TestHome::new();
        let buhin = home.open();
        OVERTAKEN_BY.set(Some(&["a"]));
        let reply = toy(&buhin, "a").unwrap();
        assert!(reply.replayed);
        assert_eq!(reply.output, ToyOutput { prepared: 1 });
        assert_eq!(project_count(&buhin), 1);
        assert_store_consistent(home.home());
    }

    #[test]
    fn a_failed_prepare_finds_the_key_used_for_another_input() {
        let home = TestHome::new();
        let buhin = home.open();
        OVERTAKEN_BY.set(Some(&["b"]));
        let error = toy(&buhin, "a").unwrap_err();
        assert_eq!(error.code(), ErrorCode::IdempotencyConflict);
        assert_eq!(project_count(&buhin), 1);
        assert_store_consistent(home.home());
    }

    #[test]
    fn a_failed_prepare_without_a_recorded_answer_is_its_error() {
        let home = TestHome::new();
        let buhin = home.open();
        // With a key and nothing recorded. The lookup does not wait for another writer.
        let other = home.open();
        let writer = other.store().begin(TransactionBehavior::Immediate).unwrap();
        OVERTAKEN_BY.set(Some(&[]));
        let error = toy(&buhin, "a").unwrap_err();
        assert_eq!(error.code(), ErrorCode::Io);
        assert_eq!(error.message(), "the file is gone");
        drop(writer);

        // Without a key, whatever is recorded.
        OVERTAKEN_BY.set(Some(&["a"]));
        let slug = "a".to_owned();
        let error = buhin
            .run::<Toy>(ToyInput { slug }, &CallMeta::default())
            .unwrap_err();
        assert_eq!(error.message(), "the file is gone");
        assert_eq!(project_count(&buhin), 1);
        assert_store_consistent(home.home());
    }

    /// The fields of an output type that may be left out when it is written but not when a
    /// remembered response is read back.
    pub(super) fn unreadable<T: JsonSchema>() -> Vec<String> {
        let mut problems = Vec::new();
        compare(
            &schema_of::<T>(Contract::Deserialize),
            &schema_of::<T>(Contract::Serialize),
            "",
            &mut problems,
        );
        problems
    }

    /// Everything `read` requires, `written` must require at the same place.
    fn compare(read: &Value, written: &Value, at: &str, problems: &mut Vec<String>) {
        match read {
            Value::Object(fields) => {
                for (name, value) in fields {
                    let at = format!("{at}/{name}");
                    match value.as_array().filter(|_| name == "required") {
                        Some(required) => {
                            let always = written["required"].as_array();
                            for field in required {
                                if !always.is_some_and(|always| always.contains(field)) {
                                    problems.push(format!("{at}: {field}"));
                                }
                            }
                        }
                        None => compare(value, &written[name], &at, problems),
                    }
                }
            }
            Value::Array(items) => {
                for (index, item) in items.iter().enumerate() {
                    compare(item, &written[index], &format!("{at}/{index}"), problems);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn every_output_can_be_read_back() {
        for operation in Buhin::registry().iter() {
            let name = operation.name;
            assert_eq!(operation.unreadable_outputs, [""; 0], "{name}");
        }
    }

    #[test]
    fn a_skipped_field_without_a_default_is_found() {
        #[derive(Serialize, Deserialize, JsonSchema)]
        struct Item {
            #[serde(default, skip_serializing_if = "Vec::is_empty")]
            good: Vec<String>,
            #[serde(skip_serializing_if = "Vec::is_empty")]
            bad: Vec<String>,
        }
        #[derive(Serialize, Deserialize, JsonSchema)]
        struct Output {
            items: Vec<Item>,
        }
        assert_eq!(
            unreadable::<Output>(),
            ["/properties/items/items/required: \"bad\""]
        );
    }

    #[test]
    fn a_handle_can_move_to_another_thread() {
        fn is_send<T: Send>() {}
        is_send::<Buhin>();
    }
}
