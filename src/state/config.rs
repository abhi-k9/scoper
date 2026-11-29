use super::*;
use serde_json::Map;

pub(super) fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}
fn fields(v: &Value, allowed: &[&str]) -> Result<()> {
    if !v
        .as_object()
        .is_some_and(|o| o.keys().all(|k| allowed.contains(&k.as_str())))
    {
        return Err(invalid("expected an object with supported fields"));
    }
    Ok(())
}
fn list(v: &Value, patterns: bool, limit: usize, budget: &mut usize) -> Result<()> {
    let items = v.as_array().ok_or(invalid("expected array"))?;
    if items.len() > limit {
        return Err(invalid("too many entries"));
    }
    for item in items {
        let s = item.as_str().ok_or(invalid("expected string"))?;
        crate::validate_path(s).map_err(|s| invalid(&s))?;
        if patterns {
            if s.trim_matches('/').is_empty() {
                return Err(invalid("glob must contain a path component"));
            }
            crate::glob::Glob::new(s, budget)
                .map_err(|_| invalid("invalid glob or pattern budget exceeded"))?;
        }
    }
    Ok(())
}
fn choice(v: &Value, key: &str, options: &[&str]) -> Result<()> {
    if let Some(value) = v.get(key)
        && !value.as_str().is_some_and(|s| options.contains(&s))
    {
        return Err(invalid(key));
    }
    Ok(())
}
pub(super) fn seed(doc: Option<&[u8]>) -> Result<(Value, Value)> {
    let v: Value = match doc {
        Some(bytes) => serde_json::from_slice(bytes).map_err(|e| invalid(&e.to_string()))?,
        None => json!({"version":1}),
    };
    fields(&v, &["version", "settings", "active", "enabled", "scopes"])?;
    if v["version"] != 1 {
        return Err((
            "unsupported_schema",
            "unsupported project config version".into(),
        ));
    }
    let mut budget = 4 * 1024 * 1024;
    let mut excludes = json!([]);
    if let Some(settings) = v.get("settings") {
        fields(
            settings,
            &["picker", "default_excludes", "compilation_database", "lsp"],
        )?;
        choice(settings, "picker", &["auto", "fzf", "telescope"])?;
        if let Some(e) = settings.get("default_excludes") {
            list(e, true, 4096, &mut budget)?;
            excludes = e.clone();
        }
        if let Some(db) = settings.get("compilation_database") {
            fields(db, &["path", "candidates"])?;
            if let Some(p) = db.get("path")
                && p != false
            {
                crate::validate_path(p.as_str().unwrap_or("")).map_err(|e| invalid(&e))?;
            }
            if let Some(c) = db.get("candidates") {
                list(c, false, 256, &mut budget)?;
            }
        }
        if let Some(l) = settings.get("lsp") {
            let times = [
                "debounce_ms",
                "prepare_timeout_ms",
                "shutdown_timeout_ms",
                "exit_timeout_ms",
            ];
            fields(
                l,
                &[
                    "mode",
                    "startup",
                    "watch",
                    "debounce_ms",
                    "prepare_timeout_ms",
                    "shutdown_timeout_ms",
                    "exit_timeout_ms",
                ],
            )?;
            choice(l, "mode", &["disabled", "native", "selected", "filtered"])?;
            choice(l, "startup", &["prepare", "fallback"])?;
            if l.get("watch").is_some_and(|v| !v.is_boolean()) {
                return Err(invalid("watch must be boolean"));
            }
            for key in times {
                if l.get(key)
                    .is_some_and(|v| !v.as_u64().is_some_and(|n| (1..=600000).contains(&n)))
                {
                    return Err(invalid(key));
                }
            }
        }
    }
    let defaults = json!({"default":{}});
    let scopes = v
        .get("scopes")
        .unwrap_or(&defaults)
        .as_object()
        .filter(|o| !o.is_empty())
        .ok_or(invalid("expected named scopes"))?;
    // Bound the expanded seed when many scopes inherit one large exclude list.
    let inherited = scopes
        .values()
        .filter(|s| s.get("exclude").is_none())
        .count();
    let default_size = serde_json::to_vec(&excludes).unwrap().len();
    if inherited.saturating_mul(default_size) > STATE_LIMIT as usize {
        return Err(invalid("expanded project defaults exceed state limit"));
    }
    let mut seeded = Map::new();
    for (name, scope) in scopes {
        if !valid_name(name) {
            return Err(invalid("invalid scope name"));
        }
        fields(scope, &["include", "exclude"])?;
        for key in ["include", "exclude"] {
            if let Some(v) = scope.get(key) {
                list(v, true, 4096, &mut budget)?;
            }
        }
        seeded.insert(name.clone(),json!({"include":scope.get("include").cloned().unwrap_or(json!([])),"exclude":scope.get("exclude").unwrap_or(&excludes)}));
    }
    let active = match v.get("active") {
        Some(a) => a
            .as_str()
            .filter(|s| v.get("scopes").is_some() && scopes.contains_key(*s))
            .ok_or(invalid("invalid active scope"))?,
        None if scopes.contains_key("default") => "default",
        None => scopes.keys().next().unwrap(),
    };
    let enabled = v
        .get("enabled")
        .map_or(Some(false), Value::as_bool)
        .ok_or(invalid("expected boolean enabled"))?;
    Ok((
        json!({"schema_version":1,"active":active,"enabled":enabled,"scopes":seeded}),
        excludes,
    ))
}

pub(super) fn validate(state: &Value) -> Result<()> {
    if state.get("schema_version").is_some_and(|v| v != 1) {
        return Err(("unsupported_schema", "unsupported state schema".into()));
    }
    let corrupt = || {
        (
            "corrupt_state",
            "invalid state document; original preserved".into(),
        )
    };
    let scopes = state["scopes"].as_object().ok_or_else(corrupt)?;
    if !state["enabled"].is_boolean()
        || !state["active"]
            .as_str()
            .is_some_and(|s| scopes.contains_key(s))
        || state.get("database_path").is_some_and(|v| !v.is_string())
    {
        return Err(corrupt());
    }
    for (name, scope) in scopes {
        if !valid_name(name)
            || !["include", "exclude"].iter().all(|k| {
                scope[*k].as_array().is_some_and(|a| {
                    a.iter().all(|v| {
                        v.as_str()
                            .is_some_and(|s| !s.is_empty() && !s.contains('\0'))
                    })
                })
            })
        {
            return Err(corrupt());
        }
    }
    Ok(())
}
