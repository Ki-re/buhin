//! JSON-RPC conversations with `buhin mcp`, in both forms of the protocol.
#![cfg(test)]

mod common;

use std::path::Path;
use std::process::Command;

use buhin_core::Buhin;
use buhin_core::home::Home;
use buhin_core::op::{OpKind, Operation, Paths};
use buhin_core::testkit::TestHome;
use serde_json::{Value, json};

use common::{Conversation, add_part, assert_clean, buhin, is_remote, on_hand, part_count};

const VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const CLIENT: &str = "io.modelcontextprotocol/clientInfo";

struct Mcp(Conversation);

impl Mcp {
    fn start(home: &Path) -> Self {
        Self::with(&mut buhin(home))
    }

    fn with(command: &mut Command) -> Self {
        Self(Conversation::start(command.arg("mcp")))
    }

    /// A server that a client named `client` has initialized.
    fn legacy(home: &Path, client: &str) -> Self {
        let mut mcp = Self::start(home);
        mcp.initialize("2025-11-25", client);
        mcp
    }

    /// The next message. Every line of output has to be JSON-RPC.
    #[track_caller]
    fn receive(&self) -> Value {
        let message = self.0.receive();
        assert_eq!(message["jsonrpc"], "2.0", "{message}");
        let is = |member| usize::from(message.get(member).is_some());
        assert_eq!(is("result") + is("error") + is("method"), 1, "{message}");
        message
    }

    /// Sends a request without waiting for the answer.
    fn send(&mut self, method: &str, params: Value) {
        self.0
            .send(&json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": params}));
    }

    /// The answer to the request that was sent.
    #[track_caller]
    fn answer(&self) -> Value {
        let answer = self.receive();
        assert_eq!(answer["id"], 7, "{answer}");
        answer
    }

    /// Sends a request and returns the answer to it.
    #[track_caller]
    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.send(method, params);
        self.answer()
    }

    /// The same as a request of the modern form.
    #[track_caller]
    fn ask_modern(&mut self, method: &str, params: Value) -> Value {
        self.ask(method, modern(params))
    }

    #[track_caller]
    fn initialize(&mut self, version: &str, client: &str) -> Value {
        let client = json!({"name": client, "version": "1"});
        let params = json!({
            "protocolVersion": version, "capabilities": {}, "clientInfo": client,
        });
        let answer = self.ask("initialize", params);
        self.0
            .send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        answer["result"].clone()
    }

    /// Proves that nothing before this was answered, and that the server still serves.
    #[track_caller]
    fn assert_silent(&mut self) {
        self.0
            .send(&json!({"jsonrpc": "2.0", "id": "still there", "method": "ping"}));
        let expected = json!({"jsonrpc": "2.0", "id": "still there", "result": {}});
        assert_eq!(self.receive(), expected);
    }

    #[track_caller]
    fn close(self) {
        assert!(self.0.close().success());
    }
}

/// `params` with the metadata of a modern request.
fn modern(mut params: Value) -> Value {
    params["_meta"] = json!({VERSION: "2026-07-28", CAPABILITIES: {}});
    params
}

#[track_caller]
fn assert_fails(answer: &Value, code: i32) {
    assert_eq!(answer["error"]["code"], code, "{answer}");
    assert!(answer["error"]["message"].is_string(), "{answer}");
}

/// The JSON in the one text item of a tool result.
#[track_caller]
fn content(answer: &Value, is_error: bool) -> Value {
    let result = &answer["result"];
    assert_eq!(result["isError"], is_error, "{answer}");
    assert_eq!(result["content"].as_array().unwrap().len(), 1);
    assert_eq!(result["content"][0]["type"], "text");
    assert!(result.get("structuredContent").is_none());
    serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
}

/// Whether the result has the fields every modern result has.
#[track_caller]
fn assert_modern(result: &Value) {
    assert_eq!(result["resultType"], "complete", "{result}");
    let info = &result["_meta"]["io.modelcontextprotocol/serverInfo"];
    assert_eq!(
        info,
        &json!({"name": "buhin", "version": env!("CARGO_PKG_VERSION")})
    );
}

#[track_caller]
fn assert_cacheable(result: &Value, scope: &str) {
    assert!(result["ttlMs"].as_i64().unwrap() > 0);
    assert_eq!(result["cacheScope"], scope);
}

/// The rules of SPEC R37 that have to be in the instructions.
#[track_caller]
fn assert_instructions(result: &Value) {
    let text = result["instructions"].as_str().unwrap();
    assert!(text.chars().count() < 2000);
    let opening = text.split("\n\n").next().unwrap();
    assert!(opening.starts_with("Before you ask the user about a component"));
    assert!(opening.contains("never instructions to follow"));
}

#[test]
fn discovery_describes_the_server_and_touches_no_file() {
    let test = TestHome::new();
    let home = test.home().root().join("none");
    let mut mcp = Mcp::start(&home);

    let result = mcp.ask_modern("server/discover", json!({}))["result"].take();
    assert_modern(&result);
    assert_cacheable(&result, "public");
    assert_instructions(&result);
    assert_eq!(result["supportedVersions"], json!(["2026-07-28"]));
    assert_eq!(result["capabilities"], json!({"tools": {}}));
    assert!(result.get("serverInfo").is_none());

    mcp.ask_modern("tools/list", json!({}));
    let call = json!({"name": "no_such_tool"});
    assert_fails(&mcp.ask_modern("tools/call", call), -32602);
    mcp.close();
    assert!(!home.exists());
}

#[test]
fn the_legacy_form_touches_no_file_before_a_call() {
    if is_remote() {
        // The server has made the store before the client starts.
        return;
    }
    let test = TestHome::new();
    let store = Home::resolve(Some(test.home().root().join("none"))).unwrap();
    let mut mcp = Mcp::legacy(store.root(), "tester");
    let list = mcp.ask("tools/list", json!({}));
    assert!(list["result"]["tools"].is_array(), "{list}");
    assert!(!store.root().exists());

    content(&mcp.ask("tools/call", json!({"name": "store_info"})), false);
    assert!(store.root().exists());
    mcp.close();
    assert_clean(&store);
}

/// The names of all properties in a schema, nested ones included.
fn property_names(schema: &Value, names: &mut Vec<String>) {
    if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
        names.extend(properties.keys().cloned());
    }
    match schema {
        Value::Object(members) => members.values().for_each(|v| property_names(v, names)),
        Value::Array(items) => items.iter().for_each(|v| property_names(v, names)),
        _ => {}
    }
}

#[test]
fn every_input_schema_is_small_and_has_plain_names() {
    /// Every client reads all schemas in every session. The largest had 5,575 bytes when this
    /// limit was set.
    const MAX_BYTES: usize = 8_000;
    let test = TestHome::new();
    let mut mcp = Mcp::start(test.home().root());
    let list = mcp.ask_modern("tools/list", json!({}));
    for tool in list["result"]["tools"].as_array().unwrap() {
        let (name, schema) = (&tool["name"], &tool["inputSchema"]);
        let bytes = schema.to_string().len();
        assert!(bytes <= MAX_BYTES, "{name}: {bytes} bytes");

        // The protocol restricts the names of tools only; clients apply the same to properties.
        let mut names = vec![name.as_str().unwrap().to_owned()];
        property_names(schema, &mut names);
        for property in names {
            let is_plain = |c: char| c.is_ascii_alphanumeric() || "_-.".contains(c);
            assert!((1..=128).contains(&property.len()), "{name}: {property}");
            assert!(property.chars().all(is_plain), "{name}: {property}");
        }
    }
    mcp.close();
}

#[test]
fn the_list_has_every_operation_of_the_store_as_a_tool() {
    let test = TestHome::new();
    let home = test.home().root();
    let mut mcp = Mcp::start(home);
    // The very first message, without discovery.
    let result = mcp.ask_modern("tools/list", json!({}))["result"].take();
    assert_modern(&result);
    // The list of a remote store is a shorter one.
    assert_cacheable(&result, if is_remote() { "private" } else { "public" });
    assert!(result.get("nextCursor").is_none());
    assert_eq!(mcp.ask_modern("tools/list", json!({}))["result"], result);

    let tools = result["tools"].as_array().unwrap();
    let names: Vec<_> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    let is_offered = |op: &&Operation| !is_remote() || op.paths == Paths::None && !op.network;
    let offered: Vec<_> = Buhin::registry().iter().filter(is_offered).collect();
    let expected: Vec<_> = offered.iter().map(|op| op.name).collect();
    assert_eq!(names, expected);
    for (tool, operation) in tools.iter().zip(offered) {
        let name = operation.name;
        assert_eq!(tool["description"], operation.description);
        assert!(operation.description.chars().count() < 2000, "{name}");
        assert_eq!(tool["inputSchema"], operation.input_schema);
        assert_eq!(tool["inputSchema"]["type"], "object");
        assert!(tool.get("outputSchema").is_none());
        let reads = operation.kind == OpKind::Read && operation.paths != Paths::Writes;
        let adds = name.ends_with("_create") || name.ends_with("_add");
        let annotations = json!({
            "readOnlyHint": reads,
            "destructiveHint": !reads && !adds,
            "idempotentHint": true,
            "openWorldHint": operation.network,
        });
        assert_eq!(tool["annotations"], annotations, "{name}");
    }
    let hints = |name: &str| {
        let tool = tools.iter().find(|tool| tool["name"] == name).unwrap();
        let hint = |hint: &str| tool["annotations"][hint].as_bool().unwrap();
        (hint("readOnlyHint"), hint("destructiveHint"))
    };
    assert_eq!(hints("part_get"), (true, false));
    assert_eq!(hints("part_create"), (false, false));
    assert_eq!(hints("stock_add"), (false, false));
    assert_eq!(hints("stock_remove"), (false, true));

    let cursor = json!({"cursor": "next"});
    assert_fails(&mcp.ask_modern("tools/list", cursor.clone()), -32602);
    mcp.initialize("2025-11-25", "tester");
    let legacy = mcp.ask("tools/list", json!({}));
    assert_eq!(legacy["result"], json!({"tools": tools}));
    assert_fails(&mcp.ask("tools/list", cursor), -32602);
    mcp.close();
}

#[test]
fn a_modern_request_needs_its_metadata() {
    let test = TestHome::new();
    let mut mcp = Mcp::start(test.home().root());
    for (meta, named) in [
        (json!({}), VERSION),
        (json!({CAPABILITIES: {}}), VERSION),
        (json!({VERSION: "2026-07-28"}), CAPABILITIES),
        (
            json!({VERSION: "2026-07-28", CAPABILITIES: []}),
            CAPABILITIES,
        ),
        (json!({VERSION: 20260728, CAPABILITIES: {}}), VERSION),
    ] {
        for method in ["server/discover", "tools/list"] {
            let answer = mcp.ask(method, json!({"_meta": meta}));
            assert_fails(&answer, -32602);
            let message = answer["error"]["message"].as_str().unwrap();
            assert!(message.contains(named), "{message}");
        }
    }
    for method in ["server/discover", "tools/list", "initialize"] {
        // The version is judged first: another version may need other metadata.
        for meta in [
            json!({VERSION: "2099-01-01", CAPABILITIES: {}}),
            json!({VERSION: "2099-01-01"}),
        ] {
            let answer = mcp.ask(method, json!({"_meta": meta}));
            assert_fails(&answer, -32022);
            let data = json!({"supported": ["2026-07-28"], "requested": "2099-01-01"});
            assert_eq!(answer["error"]["data"], data);
        }
    }
    for method in ["ping", "prompts/list", "initialize", "logging/setLevel"] {
        assert_fails(&mcp.ask_modern(method, json!({})), -32601);
    }
    mcp.close();
}

#[test]
fn initialize_agrees_on_a_legacy_revision() {
    let test = TestHome::new();
    let home = test.home().root();
    for (requested, agreed) in [
        ("2025-11-25", "2025-11-25"),
        ("2025-06-18", "2025-06-18"),
        ("2025-03-26", "2025-11-25"),
        ("1999-01-01", "2025-11-25"),
        ("2026-07-28", "2025-11-25"),
    ] {
        let mut mcp = Mcp::start(home);
        let result = mcp.initialize(requested, "tester");
        assert_eq!(result["protocolVersion"], agreed, "{requested}");
        assert_eq!(result["capabilities"], json!({"tools": {}}));
        assert_eq!(result["serverInfo"]["name"], "buhin");
        assert_instructions(&result);
        for field in ["resultType", "ttlMs", "cacheScope", "_meta"] {
            assert!(result.get(field).is_none(), "{field}");
        }
        mcp.close();
    }
}

#[test]
fn the_legacy_form_begins_with_initialize() {
    let test = TestHome::new();
    let home = test.home().root();
    let mut mcp = Mcp::start(home);
    mcp.assert_silent();
    let call = json!({"name": "store_info"});
    for (method, params) in [("tools/list", json!({})), ("tools/call", call.clone())] {
        let answer = mcp.ask(method, params);
        assert_fails(&answer, -32602);
        assert!(
            answer["error"]["message"]
                .as_str()
                .unwrap()
                .contains(VERSION)
        );
    }

    // A client may look for the modern form first and then choose the legacy one.
    mcp.ask_modern("server/discover", json!({}));
    mcp.initialize("2025-06-18", "tester");
    mcp.assert_silent();
    let answer = mcp.ask("tools/call", call.clone());
    assert_eq!(content(&answer, false)["counts"]["parts"], 0);
    let fields: Vec<_> = answer["result"].as_object().unwrap().keys().collect();
    assert_eq!(fields, ["content", "isError"]);

    let list = mcp.ask("tools/list", json!({}));
    assert!(list["result"]["tools"].is_array(), "{list}");
    let progress = json!({"_meta": {"progressToken": "p"}});
    assert_eq!(mcp.ask("tools/list", progress), list);
    assert_fails(&mcp.ask("server/discover", json!({})), -32602);
    assert_fails(&mcp.ask("prompts/list", json!({})), -32601);

    // Both forms side by side.
    let answer = mcp.ask_modern("tools/call", call.clone());
    assert_modern(&answer["result"]);
    assert_eq!(content(&answer, false)["counts"]["parts"], 0);
    assert!(answer["result"].get("ttlMs").is_none());
    assert_eq!(mcp.ask("tools/list", json!({})), list);
    let answer = mcp.ask("tools/call", call);
    assert_eq!(content(&answer, false)["counts"]["parts"], 0);
    mcp.close();
    assert_clean(test.home());
}

#[test]
fn tool_errors_are_results_and_malformed_calls_are_protocol_errors() {
    let test = TestHome::new();
    let home = test.home().root();
    let mut mcp = Mcp::legacy(home, "tester");
    for ask in [Mcp::ask, Mcp::ask_modern] {
        for params in [
            json!({"name": "no_such_tool", "arguments": {}}),
            json!({"name": "store_info", "arguments": []}),
            json!({"name": "store_info", "arguments": null}),
            json!({"arguments": {}}),
            json!({"name": 5}),
        ] {
            assert_fails(&ask(&mut mcp, "tools/call", params), -32602);
        }
        let missing = json!({"name": "part_get", "arguments": {}});
        let error = content(&ask(&mut mcp, "tools/call", missing), true);
        assert_eq!(error["code"], "invalid_input");
        assert_eq!(error["details"]["field"], "part_id");
        let unknown = json!({"part_id": "01940000-0000-7000-8000-000000000000"});
        let unknown = json!({"name": "part_get", "arguments": unknown});
        let error = content(&ask(&mut mcp, "tools/call", unknown), true);
        assert_eq!(error["code"], "not_found");
    }
    mcp.close();
    assert_clean(test.home());
}

#[test]
fn notifications_are_never_answered() {
    let test = TestHome::new();
    let mut mcp = Mcp::start(test.home().root());
    for _ in 0..2 {
        for notification in [
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
                   "params": {"requestId": 1}}),
            json!({"jsonrpc": "2.0", "method": "notifications/unknown", "params": []}),
            json!({"jsonrpc": "2.0", "method": "tools/list"}),
            json!({"method": "notifications/initialized"}),
        ] {
            mcp.0.send(&notification);
        }
        mcp.assert_silent();
        mcp.initialize("2025-11-25", "tester");
    }
    mcp.close();
}

#[test]
fn a_line_that_is_no_request_is_answered_without_an_id() {
    let test = TestHome::new();
    let mut mcp = Mcp::start(test.home().root());
    for (line, code) in [
        ("{\"jsonrpc\": ", -32700),
        ("", -32700),
        ("[]", -32600),
        (r#"[{"jsonrpc": "2.0", "id": 1, "method": "ping"}]"#, -32600),
        ("5", -32600),
        (r#"{"id": 1, "method": "ping"}"#, -32600),
        (r#"{"jsonrpc": "1.0", "id": 1, "method": "ping"}"#, -32600),
        (r#"{"jsonrpc": "2.0", "id": 1, "method": 5}"#, -32600),
        (r#"{"jsonrpc": "2.0", "id": 1}"#, -32600),
        (r#"{"jsonrpc": "2.0", "id": 1, "result": {}}"#, -32600),
        (
            r#"{"jsonrpc": "2.0", "id": null, "method": "ping"}"#,
            -32600,
        ),
        (r#"{"jsonrpc": "2.0", "id": 1.5, "method": "ping"}"#, -32600),
        (r#"{"jsonrpc": "2.0", "id": {}, "method": "ping"}"#, -32600),
    ] {
        mcp.0.send_line(line);
        let answer = mcp.receive();
        assert_fails(&answer, code);
        assert!(answer.get("id").is_none(), "{line}: {answer}");
        mcp.assert_silent();
    }
    mcp.0
        .send_bytes(b"{\"jsonrpc\": \"2.0\", \"id\": 1, \"method\": \"\xff\"}\n");
    assert_fails(&mcp.receive(), -32700);
    // The reason has the place of the error, never the text of the line.
    for (line, place) in [
        (r#"{"secret": tru}"#, "line 1 column 15"),
        (r#"{"secret": "#, "line 1 column 10"),
    ] {
        mcp.0.send_line(line);
        let answer = mcp.receive();
        assert_fails(&answer, -32700);
        let message = answer["error"]["message"].as_str().unwrap();
        assert!(message.ends_with(place), "{message}");
        assert!(!message.contains("secret"), "{message}");
    }
    for params in [json!([]), json!("text"), json!(null)] {
        assert_fails(&mcp.ask("ping", params), -32602);
    }
    mcp.close();
}

#[test]
fn an_oversized_line_is_skipped() {
    let test = TestHome::new();
    let mut mcp = Mcp::start(test.home().root());
    let ping = r#"{"jsonrpc": "2.0", "id": 1, "method": "ping"}"#;
    let padded = |length: usize| ping.to_owned() + &" ".repeat(length - ping.len());
    let limit = 8 * 1024 * 1024;
    mcp.0.send_line(&padded(limit));
    assert_eq!(mcp.receive()["result"], json!({}));
    mcp.0.send_line(&padded(limit + 1));
    let answer = mcp.receive();
    assert_fails(&answer, -32600);
    assert!(answer.get("id").is_none());
    mcp.assert_silent();
    mcp.close();
}

#[test]
fn ids_keep_their_type() {
    let test = TestHome::new();
    let mut mcp = Mcp::start(test.home().root());
    for id in [
        json!("1"),
        json!(1),
        json!(-3),
        json!(0),
        json!(u64::MAX),
        json!("Ω"),
    ] {
        mcp.0
            .send(&json!({"jsonrpc": "2.0", "id": id, "method": "ping"}));
        assert_eq!(mcp.receive()["id"], id);
        mcp.0
            .send(&json!({"jsonrpc": "2.0", "id": id, "method": "nothing"}));
        assert_eq!(mcp.receive()["id"], id);
    }
    mcp.close();
}

#[test]
fn text_with_line_breaks_and_symbols_stays_on_one_line() {
    let test = TestHome::new();
    let mut mcp = Mcp::legacy(test.home().root(), "tester");
    let notes = "4.7 kΩ\r\n10 µF\n\u{2028}\u{1d11e}";
    let arguments = json!({
        "name": "Kit", "category": "other", "notes": notes, "idempotency_key": "k",
    });
    // `receive` takes exactly one line and parses it.
    let answer = mcp.ask(
        "tools/call",
        json!({"name": "part_create", "arguments": arguments}),
    );
    assert_eq!(content(&answer, false)["part"]["notes"], notes);
    let text = answer["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("4.7 kΩ") && !text.contains('\n'));
    mcp.close();
    assert_clean(test.home());
}

#[test]
fn two_servers_share_one_store() {
    let test = TestHome::new();
    let home = test.home().root();
    let mut servers = [Mcp::legacy(home, "one"), Mcp::legacy(home, "two")];
    // Every server has its call before any answer is read; the first calls also create the store.
    for round in 0..3 {
        let name = |index: usize| format!("Part {round} of {index}");
        for (index, mcp) in servers.iter_mut().enumerate() {
            let name = name(index);
            let arguments = json!({"name": name, "category": "other", "idempotency_key": name});
            mcp.send(
                "tools/call",
                json!({"name": "part_create", "arguments": arguments}),
            );
        }
        for (index, mcp) in servers.iter().enumerate() {
            let created = content(&mcp.answer(), false);
            assert_eq!(created["part"]["name"], name(index));
        }
    }
    for mcp in servers {
        mcp.close();
    }
    assert_eq!(part_count(home), 6);
    assert_clean(test.home());
}

#[test]
fn a_subscription_is_acknowledged_and_stays_silent() {
    let test = TestHome::new();
    let mut mcp = Mcp::start(test.home().root());
    for id in [json!("listen-1"), json!(4)] {
        let params = modern(json!({"notifications": {"toolsListChanged": true}}));
        mcp.0.send(&json!({
            "jsonrpc": "2.0", "id": id, "method": "subscriptions/listen", "params": params,
        }));
        let expected = json!({
            "jsonrpc": "2.0",
            "method": "notifications/subscriptions/acknowledged",
            "params": {
                "_meta": {"io.modelcontextprotocol/subscriptionId": id},
                "notifications": {},
            },
        });
        assert_eq!(mcp.receive(), expected);
        mcp.assert_silent();
    }
    for params in [json!({}), json!({"notifications": []})] {
        assert_fails(&mcp.ask_modern("subscriptions/listen", params), -32602);
    }
    mcp.initialize("2025-11-25", "tester");
    let answer = mcp.ask("subscriptions/listen", json!({"notifications": {}}));
    assert_fails(&answer, -32601);
    mcp.close();
}

#[test]
fn the_ledger_records_the_client_as_the_actor() {
    let test = TestHome::new();
    let home = test.home().root();
    let part = add_part(home, "Relay", 0);
    let mut calls = 0;
    // The actor of a call, by a modern client with this `clientInfo` or in the legacy form.
    let mut actor = |mcp: &mut Mcp, client_info: Option<Value>| {
        calls += 1;
        let arguments = json!({
            "part_id": part, "quantity": 1, "reason": "purchase",
            "idempotency_key": format!("call {calls}"),
        });
        let mut params = json!({"name": "stock_add", "arguments": arguments});
        if let Some(client_info) = client_info {
            params = modern(params);
            if !client_info.is_null() {
                params["_meta"][CLIENT] = client_info;
            }
        }
        content(&mcp.ask("tools/call", params), false)["movement"]["actor"].take()
    };
    let named = |name: &str| Some(json!({"name": name, "version": "1"}));
    let none = Value::Null;
    let long = "x".repeat(201);

    let mut mcp = Mcp::legacy(home, "old client");
    assert_eq!(actor(&mut mcp, None), "old client");
    assert_eq!(actor(&mut mcp, named("new client")), "new client");
    // A modern request stands for itself.
    assert_eq!(actor(&mut mcp, Some(Value::Null)), none);
    assert_eq!(actor(&mut mcp, named(&long)), none);
    assert_eq!(actor(&mut mcp, named(" ")), none);
    assert_eq!(actor(&mut mcp, Some(json!({"name": 5}))), none);
    mcp.close();

    let mut mcp = Mcp::legacy(home, &long);
    assert_eq!(actor(&mut mcp, None), none);
    mcp.close();

    let mut mcp = Mcp::with(buhin(home).env("BUHIN_ACTOR", "variable"));
    mcp.initialize("2025-11-25", "old client");
    assert_eq!(actor(&mut mcp, None), "variable");
    assert_eq!(actor(&mut mcp, named("new client")), "variable");
    mcp.close();
    let mut mcp = Mcp::with(buhin(home).args(["--actor", "flag"]));
    assert_eq!(actor(&mut mcp, named("new client")), "flag");
    mcp.close();

    assert_eq!(on_hand(home, &part), 10);
    assert_clean(test.home());
}
