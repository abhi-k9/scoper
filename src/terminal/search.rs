//! Traverse and search on the calling thread. Slow stdout naturally limits
//! input and terminating the CLI also terminates the entire search.
use super::*;
use base64::prelude::*;
use grep_matcher::Matcher as _;
use grep_regex::RegexMatcherBuilder;
use grep_searcher::{BinaryDetection, SearcherBuilder, sinks};
use ignore::WalkBuilder;
use std::{
    collections::HashSet,
    fs::File,
    io::{self, BufWriter, Seek},
    path::{Path, PathBuf},
};

#[derive(clap::Args)]
pub struct Walk {
    /// Emit a header, records and a terminal summary.
    #[arg(long, conflicts_with = "json")]
    pub jsonl: bool,
    /// Include hidden paths. This is the files default.
    #[arg(long, conflicts_with = "no_hidden")]
    pub hidden: bool,
    #[arg(long)]
    pub no_hidden: bool,
    /// Follow symlinks. This is the files default.
    #[arg(long, conflicts_with = "no_follow")]
    pub follow: bool,
    #[arg(long)]
    pub no_follow: bool,
    /// Disable ignore-file filtering.
    #[arg(long)]
    pub no_ignore: bool,
}

fn field(bytes: &[u8]) -> Value {
    match std::str::from_utf8(bytes) {
        Ok(s) => json!(s),
        Err(_) => json!({"bytes":BASE64_STANDARD.encode(bytes)}),
    }
}
fn path_bytes(path: &Path) -> io::Result<&[u8]> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Ok(path.as_os_str().as_bytes())
    }
    #[cfg(not(unix))]
    {
        path.to_str()
            .map(str::as_bytes)
            .ok_or_else(|| io::Error::other("path cannot be represented in UTF-8"))
    }
}
struct Output<'a> {
    out: &'a mut dyn Write,
    jsonl: bool,
    nul: bool,
    staging: Option<BufWriter<File>>,
    count: u64,
}
#[derive(serde::Serialize)]
struct Span {
    start: usize,
    end: usize,
}

impl Output<'_> {
    fn record(&mut self, path: &Path, hit: Option<(u64, &[u8], Vec<Span>)>) -> io::Result<()> {
        let path = path_bytes(path)?;
        if self.jsonl || self.staging.is_some() {
            let record = match hit {
                None => json!({"type":"file","path":field(path)}),
                Some((line, text, spans)) => {
                    json!({"type":"match","path":field(path),"line":line,"byte_column":spans[0].start+1,"text":field(text),"spans":spans})
                }
            };
            if let Some(file) = self.staging.as_mut() {
                if self.count > 0 {
                    file.write_all(b",")?;
                }
                serde_json::to_writer(file, &record)?;
            } else {
                writeln!(self.out, "{record}")?;
            }
        } else {
            self.out.write_all(path)?;
            if let Some((line, text, _)) = hit {
                write!(self.out, ":{line}:")?;
                self.out.write_all(text)?;
            }
            self.out.write_all(if self.nul { b"\0" } else { b"\n" })?;
        }
        self.count += 1;
        Ok(())
    }
}

pub fn run(
    cli: &Cli,
    walk: &Walk,
    pattern: Option<(&str, bool)>,
    nul: bool,
    out: &mut dyn Write,
) -> Result<u8> {
    let read = state(cli, "state.read", json!({}))?;
    let root = read["project_root"].as_str().unwrap();
    let active = read["state"]["active"].as_str().unwrap();
    let scope = &read["state"]["scopes"][active];
    let matcher = Matcher::compile(
        root,
        Snapshot {
            enabled: read["state"]["enabled"] == true,
            scope: Some(active.into()),
            definition: scoper::Definition {
                include: serde_json::from_value(scope["include"].clone()).map_err(invalid)?,
                exclude: serde_json::from_value(scope["exclude"].clone()).map_err(invalid)?,
            },
        },
    )
    .map_err(invalid)?;
    let roots: Vec<PathBuf> = matcher
        .query()
        .roots
        .unwrap_or_else(|| vec![root.to_owned()])
        .into_iter()
        .map(PathBuf::from)
        .collect();
    let header = json!({"type":"header","protocol":1,"root":root,"store_version":read["version"]});
    if walk.jsonl {
        writeln!(out, "{header}").map_err(ioerr)?;
    }
    if roots.is_empty() {
        return Err((
            "missing_source",
            "no search roots exist for this scope".into(),
        ));
    }
    let regex = pattern
        .map(|(p, fixed)| {
            RegexMatcherBuilder::new()
                .case_smart(true)
                .fixed_strings(fixed)
                .line_terminator(Some(b'\n'))
                .crlf(true)
                .build(p)
        })
        .transpose()
        .map_err(invalid)?;
    let mut searcher = SearcherBuilder::new()
        .line_number(true)
        .line_terminator(grep_matcher::LineTerminator::crlf())
        .binary_detection(BinaryDetection::quit(0))
        .heap_limit(Some(16 << 20))
        .build();
    let mut output = Output {
        out,
        jsonl: walk.jsonl,
        nul,
        staging: if cli.json {
            Some(BufWriter::new(tempfile::tempfile().map_err(ioerr)?))
        } else {
            None
        },
        count: 0,
    };
    let files = pattern.is_none();
    let hidden = walk.hidden || files && !walk.no_hidden;
    let follow = walk.follow || files && !walk.no_follow;
    let root_set = std::sync::Arc::new(roots.iter().cloned().collect::<HashSet<_>>());
    for start in &roots {
        // Explicit descendant roots have their own ignore/traversal context.
        let other_roots = root_set.clone();
        let mut builder = WalkBuilder::new(start);
        builder
            .current_dir(root)
            .standard_filters(!walk.no_ignore)
            .hidden(!hidden)
            .follow_links(follow)
            .filter_entry(move |e| {
                e.file_name() != ".git" && (e.depth() == 0 || !other_roots.contains(e.path()))
            });
        for entry in builder.build() {
            let entry = entry.map_err(|e| ("io_error", e.to_string()))?;
            if let Some(err) = entry.error() {
                return Err(("io_error", err.to_string()));
            }
            let path = entry.path();
            if !entry.file_type().is_some_and(|t| t.is_file()) {
                continue;
            }
            let allowed = match path.to_str() {
                Some(s) => matcher.matches(s),
                None => matcher
                    .test_bytes(path_bytes(path).map_err(ioerr)?, false)
                    .map_err(invalid)?,
            };
            if !allowed {
                continue;
            }
            let display = path.strip_prefix(root).unwrap_or(path);
            if let Some(re) = regex.as_ref() {
                searcher
                    .search_path(
                        re,
                        path,
                        sinks::Bytes(|line, bytes| {
                            let bytes = bytes.strip_suffix(b"\n").unwrap_or(bytes);
                            let text = bytes.strip_suffix(b"\r").unwrap_or(bytes);
                            if !output.jsonl && output.staging.is_none() {
                                output.record(display, Some((line, text, Vec::new())))?;
                                return Ok(true);
                            }
                            let mut spans = Vec::new();
                            re.find_iter(text, |m| {
                                spans.push(Span {
                                    start: m.start(),
                                    end: m.end(),
                                });
                                spans.len() <= 65536
                            })
                            .map_err(io::Error::other)?;
                            if spans.len() > 65536 {
                                return Err(io::Error::other(
                                    "more than 65536 matches on one line",
                                ));
                            }
                            if !spans.is_empty() {
                                output.record(display, Some((line, text, spans)))?;
                            }
                            Ok(true)
                        }),
                    )
                    .map_err(ioerr)?;
            } else {
                output.record(display, None).map_err(ioerr)?;
            }
        }
    }
    if let Some(staged) = output.staging {
        let mut file = staged.into_inner().map_err(|e| ioerr(e.into_error()))?;
        file.rewind().map_err(ioerr)?;
        write!(output.out,"{{\"protocol\":1,\"ok\":true,\"result\":{{\"count\":{},\"store_version\":{},\"items\":[",output.count,read["version"]).map_err(ioerr)?;
        io::copy(&mut file, output.out).map_err(ioerr)?;
        writeln!(output.out, "]}}}}").map_err(ioerr)?;
    } else if walk.jsonl {
        writeln!(
            output.out,
            "{}",
            json!({"type":"summary","count":output.count})
        )
        .map_err(ioerr)?;
    }
    Ok(u8::from(!files && output.count == 0))
}
