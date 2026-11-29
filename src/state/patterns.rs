use super::*;
use crate::path::{Aliases, has_glob, relative, resolve};

/// Validate and apply the batch under the project writer lock. Invalid input
/// aborts publication, including earlier changes in the same request.
pub(super) fn edit(root: &str, op: &str, input: Value, scope: &mut Value) -> Result<Vec<Value>> {
    let (kind, action) = op.split_once('.').unwrap();
    let mut list: Vec<String> = decode(scope[kind].clone())?;
    if action == "clear" {
        decode::<Empty>(input)?;
        scope[kind] = json!([]);
        return Ok(vec![]);
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Items {
        items: Vec<String>,
    }
    let items = decode::<Items>(input)?.items;
    if items.is_empty() || items.len() > 4096 {
        return Err(invalid("expected 1..4096 items"));
    }
    let windows = cfg!(windows);
    let aliases = Aliases::default();
    let identity = |p: &str| {
        if kind == "include" {
            aliases.key(resolve(p, root, windows), windows)
        } else {
            p.to_owned()
        }
    };
    let mut keys: std::collections::HashSet<_> = list.iter().map(|p| identity(p)).collect();
    let mut outcomes = Vec::new();
    for item in items {
        crate::validate_path(&item).map_err(|e| invalid(&e))?;
        let key = identity(&item);
        let (stored, missing) = if kind == "include" {
            let full = resolve(&item, root, windows);
            let spelling = relative(&full, root).unwrap_or(&full).to_owned();
            let missing = !has_glob(&item) && !Path::new(&full).exists();
            (spelling, missing)
        } else {
            (item.clone(), false)
        };
        let changed = if action == "add" {
            if kind == "exclude" && item.trim().is_empty() {
                return Err(invalid("empty exclude pattern"));
            }
            if keys.insert(key) {
                list.push(stored.clone());
                true
            } else {
                false
            }
        } else {
            keys.remove(&key)
        };
        outcomes.push(json!({"item":item,"stored":stored,"changed":changed,"missing":missing}));
    }
    if action == "remove" {
        list.retain(|p| keys.contains(&identity(p)));
    }
    if list.len() > 4096 {
        return Err(invalid("scope list exceeds 4096 entries"));
    }
    scope[kind] = json!(list);
    if action == "add" {
        let definition = crate::Definition {
            include: decode(scope["include"].clone())?,
            exclude: decode(scope["exclude"].clone())?,
        };
        crate::Matcher::compile(
            root,
            crate::Snapshot {
                scope: None,
                enabled: true,
                definition,
            },
        )
        .map_err(|e| invalid(&e))?;
    }
    Ok(outcomes)
}
