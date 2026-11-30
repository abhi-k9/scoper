//! Recovery is an explicit compare-and-swap. Ordinary reads and saves never
//! interpret a corrupt document as permission to overwrite it.
use super::*;
use std::io::Write;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recover {
    // An editor may have applied trusted machine-local defaults.
    defaults: Option<Value>,
}

fn normalize(mut state: Value, defaults: Value) -> Value {
    if !state.is_object() {
        return defaults;
    }
    let obj = state.as_object_mut().unwrap();
    if !obj.get("database_path").is_some_and(Value::is_string) {
        obj.remove("database_path");
    }
    let scopes = obj.entry("scopes").or_insert(Value::Null);
    if !scopes.is_object() {
        *scopes = json!({});
    }
    let scopes = scopes.as_object_mut().unwrap();
    scopes.retain(|name, scope| config::valid_name(name) && scope.is_object());
    for scope in scopes.values_mut() {
        for key in ["include", "exclude"] {
            if let Some(items) = scope[key].as_array_mut() {
                items.retain(|v| {
                    v.as_str()
                        .is_some_and(|s| !s.is_empty() && !s.contains('\0'))
                });
            } else {
                scope[key] = json!([]);
            }
        }
    }
    if scopes.is_empty() {
        let seed = &defaults["scopes"];
        let default = seed
            .get("default")
            .unwrap_or(&seed[defaults["active"].as_str().unwrap()]);
        scopes.insert("default".into(), default.clone());
    }
    if !state["active"]
        .as_str()
        .is_some_and(|s| state["scopes"].get(s).is_some())
    {
        let scopes = state["scopes"].as_object().unwrap();
        state["active"] = json!(if scopes.contains_key("default") {
            "default"
        } else {
            scopes.keys().next().unwrap()
        });
    }
    state["schema_version"] = json!(1);
    state["enabled"] = json!(state["enabled"] == true);
    state
}

pub(super) fn replacement(bytes: &[u8], input: Value, fresh: Value) -> Result<Value> {
    let Recover { defaults } = decode(input)?;
    let defaults = defaults.unwrap_or(fresh);
    config::validate(&defaults)?;
    let state = match serde_json::from_slice::<Value>(bytes) {
        Ok(state) if state.as_object().is_some_and(|o| o.is_empty()) => {
            return Err(conflict("store is already valid"));
        }
        Ok(state) => match config::validate(&state) {
            Ok(()) => return Err(conflict("store is already valid")),
            Err(("corrupt_state", _)) => state,
            Err(error) => return Err(error),
        },
        // Do not discard a well-formed newer or deeply nested document just
        // because the value parser reached a resource limit.
        Err(e) if e.to_string().starts_with("recursion limit exceeded") => {
            return Err(invalid("store exceeds the JSON nesting limit"));
        }
        Err(_) => {
            // A partial object can contain an unsupported schema after the
            // syntax error. Limit automatic repair to unambiguously broken
            // legacy input. Preserve ambiguous objects for manual recovery.
            let mut significant = bytes.iter().copied().filter(|b| !b.is_ascii_whitespace());
            if bytes.starts_with(&[0xef, 0xbb, 0xbf])
                || (significant.next() == Some(b'{') && significant.next() == Some(b'"'))
            {
                return Err((
                    "corrupt_state",
                    "cannot establish schema of malformed object; original preserved".into(),
                ));
            }
            Value::Null
        }
    };
    let state = normalize(state, defaults);
    config::validate(&state)?;
    Ok(state)
}

pub(super) fn backup(path: &Path, bytes: &[u8]) -> Result<PathBuf> {
    let prefix = format!("{}.corrupt-", path.file_name().unwrap().to_string_lossy());
    let mut copy = tempfile::Builder::new()
        .prefix(&prefix)
        .tempfile_in(path.parent().unwrap())
        .map_err(storage::io)?;
    copy.write_all(bytes).map_err(storage::io)?;
    copy.as_file().sync_all().map_err(storage::io)?;
    if read(copy.path(), STATE_LIMIT)?.as_deref() != Some(bytes) {
        return Err(conflict("backup verification failed"));
    }
    let (_, backup) = copy.keep().map_err(|e| storage::io(e.error))?;
    Ok(backup)
}
