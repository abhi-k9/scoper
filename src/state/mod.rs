//! Opt-in state transactions and explicit legacy-store cutover.
mod config;
mod patterns;
mod recovery;
mod storage;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env,
    path::{Path, PathBuf},
};
use storage::{Lock, read, write};
type Error = (&'static str, String);
type Result<T> = std::result::Result<T, Error>;
const STATE_LIMIT: u64 = 16 << 20;
fn invalid(s: &str) -> Error {
    ("invalid_input", s.into())
}
fn conflict(s: &str) -> Error {
    ("state_conflict", s.into())
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn dir(key: &str) -> Result<Option<PathBuf>> {
    let Some(value) = env::var_os(key) else {
        return Ok(None);
    };
    let path = PathBuf::from(value);
    if path.to_str().is_none() || !path.is_absolute() {
        return Err(invalid(&format!("{key} must be absolute")));
    }
    Ok(Some(path))
}
fn portable() -> Result<PathBuf> {
    if let Some(path) = dir("SCOPER_STATE_DIR")? {
        return Ok(path);
    }
    let path = if cfg!(windows) {
        dir("LOCALAPPDATA")?.map(|p| p.join("Scoper/state"))
    } else if cfg!(target_os = "macos") {
        dir("HOME")?.map(|p| p.join("Library/Application Support/Scoper/state"))
    } else {
        dir("XDG_STATE_HOME")?
            .map(|p| p.join("scoper"))
            .or(dir("HOME")?.map(|p| p.join(".local/state/scoper")))
    };
    path.ok_or(invalid("set SCOPER_STATE_DIR to an absolute directory"))
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Marker {
    active: bool,
    legacy: PathBuf,
    digest: String,
    generation: String,
}
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Empty {}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Named {
    name: String,
}
fn decode<T: serde::de::DeserializeOwned>(v: Value) -> Result<T> {
    serde_json::from_value(v).map_err(|e| invalid(&e.to_string()))
}
pub const OPERATIONS: &[&str] = &[
    "database.list",
    "database.current",
    "database.prepare",
    "database.select",
    "database.clear",
    "scope.list",
    "scope.show",
    "include.list",
    "exclude.list",
    "config.export",
    "include.add",
    "include.remove",
    "include.clear",
    "exclude.clear",
    "exclude.add",
    "exclude.remove",
    "project.info",
    "state.read",
    "state.recovery-plan",
    "state.recover",
    "state.replace",
    "state.plan",
    "state.migrate",
    "state.rollback",
    "scope.create",
    "scope.select",
    "scope.delete",
    "scope.enable",
    "scope.disable",
    "scope.toggle",
];

pub fn execute(root: &str, op: &str, input: Value, expected: Option<&str>) -> Result<Value> {
    execute_with_legacy_dir(root, op, input, expected, dir("SCOPER_LEGACY_DIR")?)
}

/// An embedded editor supplies its per-instance data directory without changing
/// the process environment. Transactions use the same locks and version tokens.
pub fn execute_with_legacy_dir(
    root: &str,
    op: &str,
    input: Value,
    expected: Option<&str>,
    legacy_dir: Option<PathBuf>,
) -> Result<Value> {
    if legacy_dir
        .as_ref()
        .is_some_and(|p| !p.is_absolute() || p.to_str().is_none())
    {
        return Err(invalid("legacy directory must be an absolute UTF-8 path"));
    }
    if !input.is_object() {
        return Err(invalid("operation input must be an object"));
    }
    crate::validate_path(root).map_err(|s| invalid(&s))?;
    let cwd = env::current_dir().map_err(storage::io)?;
    let root = crate::path::resolve(
        root,
        &crate::path::normalize(
            cwd.to_str().ok_or(invalid("cwd must be UTF-8"))?,
            cfg!(windows),
        ),
        cfg!(windows),
    );
    let key = crate::path::Aliases::default().key(root.clone(), cfg!(windows));
    let name = format!("{}.json", &hash(key.as_bytes())[..16]);
    let target = portable()?.join(&name);
    // Matcher identities expand Windows short names. The Neovim store hashes
    // the normalized cwd spelling directly, including any 8.3 components.
    let legacy_key = if cfg!(windows) {
        root.to_ascii_lowercase()
    } else {
        root.clone()
    };
    let legacy_name = format!("{}.json", &hash(legacy_key.as_bytes())[..16]);
    let legacy = legacy_dir.as_ref().map(|p| p.join(&legacy_name));
    if legacy.as_ref() == Some(&target) {
        return Err(invalid("portable and legacy directories must be distinct"));
    }
    let marker_path = target.with_added_extension("migration");
    let migration = matches!(op, "state.plan" | "state.migrate" | "state.rollback");
    let mutating = !matches!(
        op,
        "scope.list"
            | "scope.show"
            | "include.list"
            | "exclude.list"
            | "config.export"
            | "state.plan"
            | "state.recovery-plan"
            | "state.read"
            | "project.info"
            | "database.list"
            | "database.current"
            | "database.prepare"
    );
    // All portable clients lock the destination first, then the legacy writer's lock.
    let _portable_lock = if mutating {
        Some(Lock::acquire(&target)?)
    } else {
        None
    };
    let _legacy_lock = if mutating {
        legacy.as_deref().map(Lock::acquire).transpose()?
    } else {
        None
    };
    let marker_bytes = read(&marker_path, 1 << 20)?;
    let marker: Option<Marker> = marker_bytes
        .as_deref()
        .map(serde_json::from_slice)
        .transpose()
        .map_err(|_| conflict("invalid migration marker"))?;
    let active = marker.as_ref().is_some_and(|m| m.active);
    if let Some(m) = &marker
        && legacy.as_ref().is_some_and(|p| p != &m.legacy)
    {
        return Err(conflict("legacy store differs from migration marker"));
    }
    if marker.is_some() && !active && legacy.is_none() {
        return Err(conflict(
            "rollback requires the configured legacy directory",
        ));
    }
    let mut source_path = legacy.clone().unwrap_or_else(|| target.clone());
    let mut source = None;
    if let Some(dir) = legacy_dir.as_ref() {
        source = read(&source_path, STATE_LIMIT)?;
        if legacy_name != name && read(&dir.join(&name), STATE_LIMIT)?.is_some() {
            return Err(conflict(
                "expanded and short root spellings address different legacy stores; inspect both paths and reconcile before writing",
            ));
        }
        let historical = dir.join(format!("{}.json", &hash(root.as_bytes())[..16]));
        if historical != source_path
            && let Some(old) = read(&historical, STATE_LIMIT)?
        {
            if source.is_some() {
                return Err(conflict(
                    "both legacy hash spellings exist; reconcile before writing",
                ));
            }
            source_path = historical;
            source = Some(old);
        }
    }
    let target_bytes = read(&target, STATE_LIMIT)?;
    if migration && legacy.is_none() {
        return Err(invalid("migration requires SCOPER_LEGACY_DIR"));
    }
    if !active && legacy.is_some() && target_bytes.is_some() && !migration && marker.is_none() {
        return Err(conflict(
            "portable state already exists; inspect migration plan",
        ));
    }
    let (file, bytes) = if active || legacy.is_none() {
        (&target, &target_bytes)
    } else {
        (&source_path, &source)
    };
    if active && target_bytes.is_none() {
        return Err(conflict("active migration target is missing"));
    }
    let project = read(&Path::new(&root).join(".scoper.json"), 1 << 20)?;
    let (fresh, excludes) = config::seed(project.as_deref())?;
    if op == "project.info" {
        decode::<Empty>(input)?;
        let config: Value = match &project {
            Some(bytes) => serde_json::from_slice(bytes).map_err(|e| invalid(&e.to_string()))?,
            None => json!({}),
        };
        return Ok(
            json!({"project_root":root,"config":config,"state_path":file,"migration_active":active}),
        );
    }
    let version = |bytes: Option<&[u8]>| {
        hash(
            &serde_json::to_vec(&(
                key.as_str(),
                file,
                bytes.map(hash),
                marker_bytes.as_deref().map(hash),
                project.as_deref().map(hash),
            ))
            .unwrap(),
        )
    };
    let token = version(bytes.as_deref());
    if expected.is_some_and(|v| v != token) {
        return Err(conflict(
            "state changed; retain overlay and reload before retrying",
        ));
    }
    if matches!(op, "state.recovery-plan" | "state.recover") {
        let original = bytes.as_deref().ok_or(conflict("store is absent"))?;
        if op == "state.recover" && expected.is_none() {
            return Err(invalid("state.recover requires if_version"));
        }
        let state = recovery::replacement(original, input, fresh)?;
        if op == "state.recovery-plan" {
            return Ok(json!({"path":file,"version":token}));
        }
        let encoded = encode(&state)?;
        let backup = recovery::backup(file, original)?;
        if read(file, STATE_LIMIT)?.as_deref() != Some(original) {
            return Err(conflict("store changed since backup"));
        }
        write(file, &encoded)?;
        return Ok(
            json!({"path":file,"exists":true,"state":state,"version":version(Some(&encoded)),"backup":backup}),
        );
    }
    let mut state: Value = match bytes {
        Some(b) => serde_json::from_slice(b).map_err(|e| ("corrupt_state", e.to_string()))?,
        None => fresh.clone(),
    };
    if state.as_object().is_some_and(|o| o.is_empty()) {
        // Historical empty objects are uninitialized stores.
        state = fresh;
    }
    config::validate(&state)?;
    if migration {
        decode::<Empty>(input)?;
        let src = source
            .as_deref()
            .ok_or(("missing_source", "legacy store is absent".into()))?;
        let digest = hash(src);
        let identical = target_bytes.as_deref() == Some(src);
        let can_import = target_bytes.is_none() || identical;
        if op == "state.plan" {
            return Ok(
                json!({"source":source_path,"target":target,"active":active,"can_import":can_import,"version":token}),
            );
        }
        if op == "state.rollback" && !active {
            return Ok(json!({"active":false}));
        }
        if active {
            if marker.as_ref().unwrap().digest != digest {
                return Err(conflict("legacy backup changed"));
            }
            if op == "state.migrate" {
                return Ok(json!({"active":true}));
            }
            if !identical {
                return Err(conflict(
                    "destination edited; export and reconcile before rollback",
                ));
            }
        } else {
            if !can_import {
                return Err(conflict("divergent migration destination"));
            }
            if !identical {
                write(&target, src)?;
            }
            if read(&target, STATE_LIMIT)?.as_deref() != Some(src) {
                return Err(conflict("migration verification failed"));
            }
        }
        let marker = Marker {
            active: op == "state.migrate",
            legacy: legacy.unwrap(),
            digest,
            generation: hash(format!("{:?}-{token}", std::time::SystemTime::now()).as_bytes()),
        };
        write(&marker_path, &serde_json::to_vec(&marker).unwrap())?;
        return Ok(json!({"active":marker.active}));
    }
    let mut outcomes = None;
    match op {
        "scope.list" | "scope.show" | "include.list" | "exclude.list" | "config.export" => {
            let active = state["active"].as_str().unwrap();
            let scopes = state["scopes"].as_object().unwrap();
            if op == "scope.show" {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Show {
                    name: Option<String>,
                }
                let show: Show = decode(input)?;
                let name = show.name.as_deref().unwrap_or(active);
                return Ok(
                    json!({"name":name,"definition":scopes.get(name).ok_or(invalid("unknown scope"))?,"version":token}),
                );
            }
            decode::<Empty>(input)?;
            if op == "scope.list" {
                return Ok(
                    json!({"names":scopes.keys().collect::<Vec<_>>(),"active":active,"enabled":state["enabled"],"version":token}),
                );
            }
            if op == "config.export" {
                let mut exported =
                    json!({"version":1,"active":active,"enabled":state["enabled"],"scopes":{}});
                for (name, scope) in scopes {
                    exported["scopes"][name] =
                        json!({"include":scope["include"],"exclude":scope["exclude"]});
                }
                if let Some(doc) = project {
                    let doc: Value =
                        serde_json::from_slice(&doc).map_err(|e| invalid(&e.to_string()))?;
                    if let Some(settings) = doc.get("settings") {
                        exported["settings"] = settings.clone();
                    }
                }
                let encoded = serde_json::to_vec(&exported).unwrap();
                if encoded.len() > 1 << 20 {
                    return Err(invalid("export exceeds project configuration limit"));
                }
                config::seed(Some(&encoded))?;
                return Ok(exported);
            }
            let kind = op.split_once('.').unwrap().0;
            return Ok(json!({"items":scopes[active][kind],"version":token}));
        }
        "exclude.clear" | "include.add" | "include.remove" | "include.clear" | "exclude.add"
        | "exclude.remove" => {
            let name = state["active"].as_str().unwrap().to_owned();
            outcomes = Some(patterns::edit(
                &root,
                op,
                input,
                &mut state["scopes"][&name],
            )?);
        }
        "database.prepare" | "database.list" | "database.current" => {
            let mut result =
                crate::database::operation(&root, op, input, &state, project.as_deref())?;
            result["version"] = json!(token);
            return Ok(result);
        }
        "database.select" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Select {
                path: String,
            }
            state["database_path"] = json!(crate::database::selected(
                &root,
                &decode::<Select>(input)?.path
            )?);
        }
        "database.clear" => {
            decode::<Empty>(input)?;
            state.as_object_mut().unwrap().remove("database_path");
        }
        "state.replace" => {
            if expected.is_none() {
                return Err(invalid("state.replace requires if_version"));
            }
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Replace {
                state: Value,
                #[serde(default)]
                editor_fields_only: bool,
            }
            let replacement = decode::<Replace>(input)?;
            config::validate(&replacement.state)?;
            if replacement.editor_fields_only {
                // The editor's JSON decoder cannot round-trip arbitrary-precision
                // extension numbers. Copy only the fields its UI actually edits.
                let edited = replacement.state;
                state["active"] = edited["active"].clone();
                state["enabled"] = edited["enabled"].clone();
                if let Some(db) = edited.get("database_path") {
                    state["database_path"] = db.clone();
                } else {
                    state.as_object_mut().unwrap().remove("database_path");
                }
                let scopes = state["scopes"].as_object_mut().unwrap();
                let next = edited["scopes"].as_object().unwrap();
                scopes.retain(|name, _| next.contains_key(name));
                for (name, scope) in next {
                    let entry = scopes.entry(name.clone()).or_insert_with(|| json!({}));
                    for field in ["include", "exclude"] {
                        entry[field] = scope[field].clone();
                    }
                }
            } else {
                state = replacement.state;
            }
        }
        "scope.create" | "scope.select" | "scope.delete" => {
            let Named { name } = decode(input)?;
            if !config::valid_name(&name) {
                return Err(invalid("invalid scope name"));
            }
            let scopes = state["scopes"].as_object_mut().unwrap();
            if op == "scope.create" {
                if scopes.contains_key(&name) {
                    return Err(invalid("scope already exists"));
                }
                scopes.insert(name.clone(), json!({"include":[],"exclude":excludes}));
            } else if !scopes.contains_key(&name) {
                return Err(invalid("missing scope"));
            }
            if op == "scope.delete" {
                if scopes.len() == 1 {
                    return Err(invalid("cannot delete last scope"));
                }
                scopes.remove(&name);
                let fallback = if scopes.contains_key("default") {
                    "default"
                } else {
                    scopes.keys().next().unwrap()
                }
                .to_owned();
                if state["active"] == name {
                    state["active"] = json!(fallback);
                }
            } else {
                state["active"] = json!(name);
            }
        }
        "scope.enable" | "scope.disable" | "scope.toggle" => {
            decode::<Empty>(input)?;
            if op == "scope.toggle" && expected.is_none() {
                return Err(invalid("toggle requires if_version"));
            }
            state["enabled"] =
                json!(op == "scope.enable" || op == "scope.toggle" && state["enabled"] == false);
        }
        "state.read" => {
            decode::<Empty>(input)?;
            return Ok(
                json!({"project_root":root,"path":file,"exists":bytes.is_some(),"state":state,"version":token}),
            );
        }
        _ => return Err(("unsupported_operation", "unknown state operation".into())),
    }
    state["schema_version"] = json!(1);
    let encoded = encode(&state)?;
    write(file, &encoded)?;
    let mut result = json!({"state":state,"version":version(Some(&encoded)),"persisted":true});
    if let Some(items) = outcomes {
        result["items"] = json!(items);
    }
    Ok(result)
}

fn encode(state: &Value) -> Result<Vec<u8>> {
    let mut encoded = serde_json::to_vec(state).unwrap();
    encoded.push(b'\n');
    if encoded.len() as u64 > STATE_LIMIT {
        return Err(invalid("state exceeds size limit"));
    }
    Ok(encoded)
}
