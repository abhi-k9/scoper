//! Captured scope membership and query planning, independent of any editor.
mod glob;
mod path;

use glob::{Glob, GlobError};
use path::{Aliases, absolute, normalize, resolve};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub include: Vec<String>,
    pub exclude: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub scope: Option<String>,
    pub enabled: bool,
    pub definition: Definition,
}

#[derive(Serialize)]
pub struct Query {
    pub restricted: bool,
    pub roots: Option<Vec<String>>,
    pub missing: Vec<String>,
    pub excludes: Vec<String>,
}

struct Include {
    literal: String,
    pattern: Option<Glob>,
    region: String,
}

enum Base {
    Component,
    Relative,
    Absolute,
    Anchored,
}

struct Exclude {
    base: Base,
    pattern: Glob,
    anchored: Option<Glob>,
    descendants: bool,
}

fn prefixes(s: &[u8]) -> impl Iterator<Item = &[u8]> {
    s.iter()
        .enumerate()
        .filter(|(i, b)| *i != 0 && **b == b'/')
        .map(|(i, _)| &s[..i])
        .chain(Some(s))
}

impl Exclude {
    fn new(
        pattern: &str,
        windows: bool,
        aliases: &Aliases,
        budget: &mut usize,
    ) -> Result<Self, String> {
        let p = if absolute(pattern, windows) {
            aliases.key(pattern.to_owned(), windows)
        } else if windows {
            pattern.to_ascii_lowercase()
        } else {
            pattern.to_owned()
        };
        let p = p.trim_end_matches('/');
        if p.is_empty() {
            return Err("exclude must contain a path component".into());
        }
        let drive = p.as_bytes().get(1) == Some(&b':') && p.as_bytes()[0].is_ascii_alphabetic();
        let base = if drive || p.starts_with("//") {
            Base::Absolute
        } else if p.starts_with('/') {
            Base::Anchored
        } else if p.contains('/') {
            Base::Relative
        } else {
            Base::Component
        };
        let anchored = if matches!(base, Base::Anchored) {
            Some(Glob::new(p.trim_start_matches('/'), budget)?)
        } else {
            None
        };
        Ok(Self {
            base,
            pattern: Glob::new(p, budget)?,
            anchored,
            descendants: pattern.ends_with("/**"),
        })
    }

    fn matches(&self, abs: &[u8], rel: &[u8]) -> bool {
        match self.base {
            Base::Component => rel.split(|b| *b == b'/').any(|s| self.pattern.matches(s)),
            Base::Relative => prefixes(rel).any(|s| self.pattern.matches(s)),
            Base::Absolute => prefixes(abs).any(|s| self.pattern.matches(s)),
            Base::Anchored => {
                prefixes(abs).any(|s| self.pattern.matches(s))
                    || prefixes(rel).any(|s| self.anchored.as_ref().unwrap().matches(s))
            }
        }
    }
}

pub struct Matcher {
    aliases: Aliases,
    root: String,
    root_key: String,
    windows: bool,
    enabled: bool,
    definition: Definition,
    includes: Vec<Include>,
    excludes: Vec<Exclude>,
}

pub fn validate_path(s: &str) -> Result<(), String> {
    if s.is_empty() || s.contains('\0') {
        Err("expected a nonempty path without NUL".into())
    } else {
        Ok(())
    }
}

// Extract the glob from the supplied expression before resolving its literal
// directory. The project root itself may legally contain glob metacharacters.
fn include_parts(entry: &str, root: &str, windows: bool) -> (String, Option<String>) {
    let normalized = normalize(entry, windows);
    let Some(first) = normalized.find(['*', '?', '[', '{']) else {
        return (resolve(entry, root, windows), None);
    };
    let split = normalized[..first]
        .rfind('/')
        .map(|i| i + 1)
        .unwrap_or_else(|| {
            if windows && normalized.as_bytes().get(1) == Some(&b':') {
                2
            } else {
                0
            }
        });
    let base = if split == 0 {
        "."
    } else {
        &normalized[..split]
    };
    let pattern = &normalized[split..];
    (
        resolve(base, root, windows),
        Some(if windows {
            pattern.to_ascii_lowercase()
        } else {
            pattern.to_owned()
        }),
    )
}

impl Matcher {
    pub fn compile(root: &str, snapshot: Snapshot) -> Result<Self, String> {
        Self::compile_for(root, snapshot, cfg!(windows))
    }

    fn compile_for(root: &str, snapshot: Snapshot, windows: bool) -> Result<Self, String> {
        validate_path(root)?;
        let root = normalize(root, windows);
        if !absolute(&root, windows) {
            return Err("project_root must be absolute".into());
        }
        let definition = snapshot.definition;
        if definition.include.len() > 4096 || definition.exclude.len() > 4096 {
            return Err("scope list exceeds 4096 entries".into());
        }
        let aliases = Aliases::default();
        let mut budget = 4 * 1024 * 1024;
        let mut includes = Vec::new();
        let mut excludes = Vec::new();
        for entry in &definition.include {
            validate_path(entry)?;
            let literal = aliases.key(resolve(entry, &root, windows), windows);
            let (region, suffix) = include_parts(entry, &root, windows);
            let region = aliases.key(region, windows);
            let pattern = if let Some(suffix) = suffix {
                match Glob::new(&suffix, &mut budget) {
                    Ok(glob) => Some(glob),
                    // A legacy include can be a real literal name with unmatched
                    // brackets. It still has its ordinary path-prefix behavior.
                    Err(GlobError::Syntax(_)) => None,
                    Err(e) => return Err(e.into()),
                }
            } else {
                None
            };
            includes.push(Include {
                literal,
                pattern,
                region,
            });
        }
        for entry in &definition.exclude {
            validate_path(entry)?;
            excludes.push(Exclude::new(entry, windows, &aliases, &mut budget)?);
        }
        Ok(Self {
            root_key: aliases.key(root.clone(), windows),
            aliases,
            root,
            windows,
            enabled: snapshot.enabled,
            definition,
            includes,
            excludes,
        })
    }

    fn restricted(&self) -> bool {
        self.enabled && !(self.includes.is_empty() && self.excludes.is_empty())
    }

    pub fn matches(&self, candidate: &str) -> bool {
        if !self.restricted() {
            return true;
        }
        let abs = self
            .aliases
            .key(resolve(candidate, &self.root, self.windows), self.windows);
        self.matches_absolute_bytes(abs.as_bytes())
    }

    /// A lexically normalized absolute path. Walkers on Unix can carry raw
    /// filename bytes all the way through the compiled scope predicate.
    fn matches_absolute_bytes(&self, abs: &[u8]) -> bool {
        use path::relative_bytes;
        if !self.restricted() {
            return true;
        }
        let project = relative_bytes(abs, self.root_key.as_bytes());
        let allowed = |rel: &[u8]| !self.excludes.iter().any(|ex| ex.matches(abs, rel));
        if self.includes.is_empty() {
            return allowed(project.unwrap_or(abs));
        }
        let mut admitted = false;
        for include in &self.includes {
            let literal = relative_bytes(abs, include.literal.as_bytes());
            let by_glob = include.pattern.as_ref().is_some_and(|p| {
                relative_bytes(abs, include.region.as_bytes())
                    .is_some_and(|suffix| suffix != b"." && p.matches(suffix))
            });
            if literal.is_none() && !by_glob {
                continue;
            }
            if self.excludes.is_empty() {
                return true;
            }
            if let Some(rel) = project {
                return allowed(rel);
            }
            if literal.is_some_and(|rel| !allowed(rel))
                || (by_glob
                    && !allowed(relative_bytes(abs, include.region.as_bytes()).unwrap_or(abs)))
            {
                return false;
            }
            admitted = true;
        }
        admitted
    }

    /// True only for a directory provably outside the captured scope.
    pub fn excluded_directory(&self, candidate: &str) -> bool {
        if !self.restricted() {
            return false;
        }
        let abs = self
            .aliases
            .key(resolve(candidate, &self.root, self.windows), self.windows);
        self.excluded_absolute_bytes(abs.as_bytes())
    }

    fn excluded_absolute_bytes(&self, abs: &[u8]) -> bool {
        use path::relative_bytes;
        if !self.restricted() {
            return false;
        }
        let Some(rel) = relative_bytes(abs, self.root_key.as_bytes()) else {
            return false;
        };
        if rel == b"." {
            return false;
        }
        if self.excludes.iter().any(|e| e.matches(abs, rel)) {
            return true;
        }
        if self.excludes.iter().any(|e| e.descendants) {
            let absolute_directory = [abs, b"/"].concat();
            let relative_directory = [rel, b"/"].concat();
            if self
                .excludes
                .iter()
                .any(|e| e.descendants && e.matches(&absolute_directory, &relative_directory))
            {
                return true;
            }
        }
        !self.includes.is_empty()
            && !self.includes.iter().any(|i| {
                let region = i.region.as_bytes();
                relative_bytes(region, abs).is_some() || relative_bytes(abs, region).is_some()
            })
    }

    /// Lossless wire-path predicate. Unix byte paths share the same lexical
    /// scope rules as strings and are never opened by this operation.
    pub fn test_bytes(&self, path: &[u8], directory: bool) -> Result<bool, String> {
        if let Ok(text) = std::str::from_utf8(path) {
            validate_path(text)?;
            return Ok(if directory {
                self.excluded_directory(text)
            } else {
                self.matches(text)
            });
        }
        if self.windows || path.is_empty() || path.contains(&0) {
            return Err("invalid native path bytes".into());
        }
        let absolute = if path.starts_with(b"/") {
            path.to_vec()
        } else {
            [self.root.trim_end_matches('/').as_bytes(), b"/", path].concat()
        };
        let mut components = Vec::new();
        for part in absolute.split(|b| *b == b'/') {
            match part {
                b"" | b"." => {}
                b".." => {
                    components.pop();
                }
                s => components.push(s),
            }
        }
        let mut key = if absolute.starts_with(b"//") && !absolute.starts_with(b"///") {
            b"//".to_vec()
        } else {
            b"/".to_vec()
        };
        key.extend(components.join(&b'/'));
        Ok(if directory {
            self.excluded_absolute_bytes(&key)
        } else {
            self.matches_absolute_bytes(&key)
        })
    }

    /// Capture usable lexical roots without walking the tree or expanding globs.
    pub fn query(&self) -> Query {
        let mut result = Query {
            restricted: self.restricted(),
            roots: None,
            missing: Vec::new(),
            excludes: Vec::new(),
        };
        if !result.restricted {
            return result;
        }
        result.excludes.clone_from(&self.definition.exclude);
        let mut roots = Vec::new();
        let mut seen = HashSet::new();
        let entries: Vec<&str> = if self.definition.include.is_empty() {
            vec!["."]
        } else {
            self.definition.include.iter().map(String::as_str).collect()
        };
        for entry in entries {
            let (region, pattern) = include_parts(entry, &self.root, self.windows);
            // Protocol v1 searches the parent if normalization cancels the
            // original wildcard, e.g. */../src. The host supplies its own roots.
            let region = if pattern.is_none() && path::has_glob(entry) {
                resolve("..", &region, self.windows)
            } else {
                region
            };
            let root = region.as_str();
            if std::fs::metadata(root).is_ok_and(|m| m.is_dir() || m.is_file()) {
                if seen.insert(if self.windows {
                    root.to_ascii_lowercase()
                } else {
                    root.to_owned()
                }) {
                    roots.push(root.to_owned());
                }
            } else {
                result.missing.push(entry.to_owned());
            }
        }
        result.roots = Some(roots);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(includes: &[&str], excludes: &[&str]) -> Snapshot {
        Snapshot {
            scope: None,
            enabled: true,
            definition: Definition {
                include: includes.iter().map(|s| s.to_string()).collect(),
                exclude: excludes.iter().map(|s| s.to_string()).collect(),
            },
        }
    }

    #[test]
    fn project_root_is_literal_for_relative_globs() {
        let m = Matcher::compile_for("/repo[ab]", snapshot(&["src/**/*.c"], &[]), false).unwrap();
        assert!(m.matches("/repo[ab]/src/a.c"));
        assert!(!m.matches("/repoa/src/a.c"));
        assert!(m.excluded_directory("/repo[ab]/docs"));
        assert!(!m.excluded_directory("/repo[ab]/src"));
    }

    #[test]
    fn volume_root_remains_literal_for_globs() {
        assert_eq!(include_parts("d:/**/*.cpp", "c:/repo", true).0, "d:/");
    }

    #[test]
    fn windows_globs_and_disjoint_directories() {
        let m = Matcher::compile_for(
            r"C:\Work $NAME\Project",
            snapshot(&[r"SRC\Library", r"C:\Build\Lib\**\*.cpp"], &["build"]),
            true,
        )
        .unwrap();
        assert!(m.matches("c:/build/LIB/src/new.cpp"));
        assert!(!m.matches("c:/build/LIB/build/new.cpp"));
        assert!(m.matches(r"\Work $NAME\project\src\library\x.h"));
        assert!(m.excluded_directory("C:/work $name/project/src/library-other"));
        assert!(!m.excluded_directory("c:/work $name/project/src"));
        assert!(!m.excluded_directory("c:/build/lib"));
    }

    #[test]
    fn windows_unc_globs() {
        let m = Matcher::compile_for(
            "c:/project",
            snapshot(
                &["//server/share/sdk/**/*.c"],
                &["//SERVER/SHARE/sdk/private/**"],
            ),
            true,
        )
        .unwrap();
        assert!(m.matches(r"\\?\UNC\SERVER\SHARE\SDK\x.C"));
        assert!(!m.matches("//server/share/sdk/private/x.c"));
        assert!(!m.matches("//other/share/sdk/x.c"));
    }

    #[test]
    fn outside_excludes_apply_to_each_admitting_base() {
        for includes in [["/lib", "/lib/vendor"], ["/lib/vendor", "/lib"]] {
            let m =
                Matcher::compile_for("/repo", snapshot(&includes, &["vendor/gen"]), false).unwrap();
            assert!(!m.matches("/lib/vendor/gen/out.cpp"));
            assert!(m.matches("/lib/vendor/other/out.cpp"));
        }
    }
}
pub mod database;
pub mod state;
