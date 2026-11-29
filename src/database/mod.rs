//! Compilation database discovery and preparation. All subprocess and clangd
//! lifecycle decisions belong to the caller.
mod worker;
use crate::{Matcher, Snapshot, validate_path};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    env, fs,
    path::{Path, PathBuf},
};
type Error = (&'static str, String);
type Result<T> = std::result::Result<T, Error>;
const NAME: &str = "compile_commands.json";
fn invalid(s: impl ToString) -> Error {
    ("invalid_input", s.to_string())
}
fn ioerr(e: std::io::Error) -> Error {
    ("io_error", e.to_string())
}
fn candidate(root: &str, path: &str) -> Result<PathBuf> {
    validate_path(path).map_err(invalid)?;
    let full = PathBuf::from(crate::path::resolve(path, root, cfg!(windows)));
    Ok(if full.is_dir() { full.join(NAME) } else { full })
}
pub(crate) fn selected(root: &str, path: &str) -> Result<PathBuf> {
    let p = candidate(root, path)?;
    if !p.is_file() {
        return Err((
            "missing_source",
            format!("expected a compilation database at {}", p.display()),
        ));
    }
    Ok(p)
}
struct Selection {
    path: Option<PathBuf>,
    matches: Vec<PathBuf>,
    reason: &'static str,
}
fn discover(root: &str, settings: &Value, saved: Option<&str>) -> Result<Selection> {
    let explicit = saved.or(settings["path"].as_str());
    if let Some(path) = explicit {
        let full = candidate(root, path)?;
        let matches: Vec<_> = full.is_file().then_some(full).into_iter().collect();
        return Ok(Selection {
            path: matches.first().cloned(),
            matches,
            reason: if saved.is_some() {
                "saved"
            } else {
                "configured"
            },
        });
    }
    if settings["path"] == false {
        return Ok(Selection {
            path: None,
            matches: vec![],
            reason: "disabled",
        });
    }
    let ordered = settings["candidates"].as_array();
    let paths = if let Some(list) = ordered {
        list.iter()
            .map(|v| candidate(root, v.as_str().ok_or(invalid("expected candidate path"))?))
            .collect::<Result<Vec<_>>>()?
    } else {
        let mut paths = vec![
            Path::new(root).join(NAME),
            Path::new(root).join("build").join(NAME),
            Path::new(root).join("out").join(NAME),
        ];
        let mut extra = Vec::new();
        for (i, entry) in fs::read_dir(root).map_err(ioerr)?.enumerate() {
            if i >= 4096 {
                return Err((
                    "discovery_limit",
                    "more than 4096 project entries; configure candidates".into(),
                ));
            }
            let entry = entry.map_err(ioerr)?;
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with("cmake-build-")
                && entry.path().is_dir()
            {
                extra.push(entry.path().join(NAME));
            }
            if paths.len() + extra.len() > 256 {
                return Err((
                    "discovery_limit",
                    "more than 256 candidates; configure candidates".into(),
                ));
            }
        }
        extra.sort();
        paths.extend(extra);
        paths
    };
    let mut seen = HashSet::new();
    let mut matches = Vec::new();
    for path in paths {
        if path.is_file() && seen.insert(fs::canonicalize(&path).map_err(ioerr)?) {
            if path.to_str().is_none() {
                return Err(invalid("database paths must be UTF-8"));
            }
            matches.push(path);
        }
    }
    let ambiguous = ordered.is_none() && matches.len() > 1;
    Ok(Selection {
        path: if ambiguous {
            None
        } else {
            matches.first().cloned()
        },
        matches,
        reason: if ambiguous { "ambiguous" } else { "discovered" },
    })
}

pub fn cache() -> Result<PathBuf> {
    let value = |key| env::var_os(key).map(PathBuf::from);
    let base = value("SCOPER_CACHE_DIR")
        .or_else(|| {
            if cfg!(windows) {
                value("LOCALAPPDATA").map(|p| p.join("Scoper/cache"))
            } else if cfg!(target_os = "macos") {
                value("HOME").map(|p| p.join("Library/Caches/Scoper"))
            } else {
                value("XDG_CACHE_HOME")
                    .or_else(|| value("HOME").map(|p| p.join(".cache")))
                    .map(|p| p.join("scoper"))
            }
        })
        .filter(|p| p.is_absolute() && p.to_str().is_some())
        .ok_or(invalid("set SCOPER_CACHE_DIR to an absolute UTF-8 path"))?;
    Ok(base)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Options {
    mode: Option<String>,
    snapshot: Option<Snapshot>,
}
pub(crate) fn operation(
    root: &str,
    op: &str,
    input: Value,
    state: &Value,
    doc: Option<&[u8]>,
) -> Result<Value> {
    let opts: Options = serde_json::from_value(input).map_err(invalid)?;
    let config: Value = doc
        .map(serde_json::from_slice)
        .transpose()
        .map_err(invalid)?
        .unwrap_or(Value::Null);
    let settings = &config["settings"];
    let mode = opts
        .mode
        .as_deref()
        .or(settings["lsp"]["mode"].as_str())
        .unwrap_or("disabled");
    if !["disabled", "native", "selected", "filtered"].contains(&mode) {
        return Err(invalid("unknown integration mode"));
    }
    if op == "database.prepare" && matches!(mode, "disabled" | "native") {
        return Ok(json!({"mode":mode,"kind":mode,"directory":null}));
    }
    let mut choice = discover(
        root,
        &settings["compilation_database"],
        state["database_path"].as_str(),
    )?;
    if op != "database.prepare" {
        if opts.snapshot.is_some() || opts.mode.is_some() {
            return Err(invalid("selection query takes no options"));
        }
        // A saved or configured override resolves without traversing the project.
        // Listing is explicit and should still offer the other build choices.
        if op == "database.list" && matches!(choice.reason, "saved" | "configured" | "disabled") {
            let mut settings = settings["compilation_database"].clone();
            if let Some(fields) = settings.as_object_mut() {
                fields.remove("path");
            }
            let alternatives = discover(root, &settings, None)?;
            let mut identities = HashSet::new();
            let mut listed = Vec::new();
            for path in choice.matches.into_iter().chain(alternatives.matches) {
                if identities.insert(fs::canonicalize(&path).map_err(ioerr)?) {
                    listed.push(path);
                }
            }
            choice.matches = listed;
        }
        return Ok(
            json!({"selection":choice.reason,"source":choice.path,"matches":choice.matches,"saved":state["database_path"],"mode":mode}),
        );
    }
    let cc = choice.path.ok_or_else(|| {
        (
            "unavailable",
            format!(
                "database selection {} has no unique usable source",
                choice.reason
            ),
        )
    })?;
    let snapshot = match opts.snapshot {
        Some(s) => s,
        None => {
            let name = state["active"].as_str().unwrap();
            let def = &state["scopes"][name];
            serde_json::from_value(json!({"enabled":state["enabled"],"definition":{"include":def["include"],"exclude":def["exclude"]}})).map_err(invalid)?
        }
    };
    let restricted = mode == "filtered"
        && snapshot.enabled
        && !(snapshot.definition.include.is_empty() && snapshot.definition.exclude.is_empty());
    let mut result = if !restricted && cc.file_name().is_some_and(|n| n == NAME) {
        json!({"kind":"selected","directory":cc.parent(),"source":cc})
    } else {
        let matcher = restricted
            .then(|| Matcher::compile(root, snapshot))
            .transpose()
            .map_err(invalid)?;
        worker::publish(&cc, &cache()?, matcher.as_ref())?
    };
    result["mode"] = json!(mode);
    result["selection"] = json!(choice.reason);
    Ok(result)
}

/// Private adapter entry point. The editor supplies its captured source and
/// private cache directory, independently of portable state and discovery.
pub fn captured(root: &str, source: &str, cache: &str, scope: Option<Snapshot>) -> Result<Value> {
    if ![root, source, cache]
        .iter()
        .all(|s| Path::new(s).is_absolute() && !s.contains('\0'))
    {
        return Err(invalid("captured paths must be absolute"));
    }
    let matcher = scope
        .map(|s| Matcher::compile(root, s))
        .transpose()
        .map_err(invalid)?;
    worker::publish(Path::new(source), Path::new(cache), matcher.as_ref())
}
