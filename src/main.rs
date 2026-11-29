mod terminal;
use base64::prelude::*;
use scoper::{Matcher, Snapshot};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{self, Read};
use std::process::ExitCode;

const LIMIT: u64 = 1024 * 1024;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    protocol: u32,
    id: Option<String>,
    project_root: String,
    op: String,
    input: Value,
    if_version: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    snapshot: Snapshot,
    paths: Option<Vec<WirePath>>,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum WirePath {
    Text(String),
    Encoded { bytes: String },
}

fn api(req: Request) -> Result<Value, (&'static str, String)> {
    if req.protocol != 1 {
        return Err(("unsupported_protocol", "expected protocol 1".into()));
    }
    let invalid = |s| ("invalid_input", s);
    if scoper::state::OPERATIONS.contains(&req.op.as_str()) {
        return scoper::state::execute(
            &req.project_root,
            &req.op,
            req.input,
            req.if_version.as_deref(),
        );
    }
    if !matches!(
        req.op.as_str(),
        "scope.match" | "scope.query" | "scope.excluded_directory"
    ) {
        return Err(("unsupported_operation", "unknown operation".into()));
    }
    if req.if_version.is_some() {
        return Err(invalid("matcher operations take no if_version".into()));
    }
    let input: Input = serde_json::from_value(req.input).map_err(|e| invalid(e.to_string()))?;
    let matcher = Matcher::compile(&req.project_root, input.snapshot).map_err(invalid)?;
    match req.op.as_str() {
        "scope.match" | "scope.excluded_directory" => {
            let paths = input
                .paths
                .ok_or_else(|| invalid("paths must be an array".into()))?;
            let mut matches = Vec::with_capacity(paths.len());
            for path in paths {
                let bytes = match path {
                    WirePath::Text(s) => s.into_bytes(),
                    WirePath::Encoded { bytes } => BASE64_STANDARD
                        .decode(bytes)
                        .map_err(|e| invalid(e.to_string()))?,
                };
                matches.push(
                    matcher
                        .test_bytes(&bytes, req.op == "scope.excluded_directory")
                        .map_err(invalid)?,
                );
            }
            Ok(json!({ "matches": matches }))
        }
        "scope.query" if input.paths.is_none() => Ok(json!(matcher.query())),
        "scope.query" => Err(invalid("scope.query takes no paths".into())),
        _ => Err(("unsupported_operation", "unknown operation".into())),
    }
}

fn response(args: &[String]) -> (Value, u8) {
    let fail = |code, msg: String| {
        (
            json!({"protocol":1,"ok":false,"error":{"code":code,"message":msg}}),
            2,
        )
    };
    if args.len() != 3 || args[..2] != ["api", "--protocol"] {
        return fail("usage", "expected api --protocol 1".into());
    }
    if args[2] != "1" {
        return fail("unsupported_protocol", "expected protocol 1".into());
    }
    let mut data = Vec::new();
    if let Err(e) = io::stdin().take(LIMIT + 1).read_to_end(&mut data) {
        return (
            json!({"protocol":1,"ok":false,"error":{"code":"io_error","message":e.to_string()}}),
            5,
        );
    }
    if data.len() as u64 > LIMIT {
        return fail("request_too_large", "request exceeds 1 MiB".into());
    }
    let req: Request = match serde_json::from_slice(&data) {
        Ok(r) => r,
        Err(e) if e.is_syntax() || e.is_eof() => return fail("invalid_json", e.to_string()),
        Err(e) => {
            let (mut reply, status) = fail("invalid_input", e.to_string());
            // A well-formed envelope can still have an invalid payload.
            if let Ok(value) = serde_json::from_slice::<Value>(&data)
                && let Some(id) = value.get("id").and_then(Value::as_str)
            {
                reply["id"] = Value::String(id.to_owned());
            }
            return (reply, status);
        }
    };
    let id = req.id.clone();
    let (mut reply, status) = match api(req) {
        Ok(result) => (json!({"protocol":1,"ok":true,"result":result}), 0),
        Err((code, message)) => {
            let (reply, _) = fail(code, message);
            let status = exit_status(code);
            (reply, status)
        }
    };
    if let Some(id) = id {
        reply["id"] = Value::String(id);
    }
    (reply, status)
}

fn version() -> Value {
    let capabilities = ["scope.match", "scope.query", "scope.excluded_directory"]
        .into_iter()
        .chain(scoper::state::OPERATIONS.iter().copied())
        .collect::<Vec<_>>();
    json!({"version":env!("CARGO_PKG_VERSION"),"protocols":[1],"capabilities":capabilities,"stream_commands":["files","grep"]})
}
fn exit_status(code: &str) -> u8 {
    match code {
        "state_conflict" | "state_busy" | "stale_source" => 3,
        "unsupported_schema" | "missing_source" | "unavailable" | "discovery_limit" => 4,
        "io_error" | "corrupt_state" | "invalid_database" | "cache_corrupt" => 5,
        _ => 2,
    }
}
fn main() -> ExitCode {
    ExitCode::from(terminal::entry())
}
