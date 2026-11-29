mod search;
use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use scoper::{Matcher, Snapshot};
use serde_json::{Value, json};
use std::io::{self, Write};

type Error = (&'static str, String);
type Result<T> = std::result::Result<T, Error>;
fn invalid(e: impl ToString) -> Error {
    ("invalid_input", e.to_string())
}
fn ioerr(e: io::Error) -> Error {
    ("io_error", e.to_string())
}

#[derive(Parser)]
#[command(
    name = "scoper",
    about = "Manage project scopes, search files and prepare compilation databases",
    disable_version_flag = true
)]
pub struct Cli {
    /// Project root, relative to the invoking process or absolute.
    #[arg(long, global = true, default_value = ".")]
    project_root: String,
    /// Emit a protocol-v1 JSON response.
    #[arg(long, global = true)]
    json: bool,
    /// Apply only to this captured store version.
    #[arg(long, global = true)]
    if_version: Option<String>,
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    Version,
    /// Read one JSON request from stdin.
    Api {
        #[arg(long)]
        protocol: u32,
    },
    Project {
        #[command(subcommand)]
        action: Project,
    },
    Status,
    Doctor,
    Scope {
        #[command(subcommand)]
        action: Scope,
    },
    Include {
        #[command(subcommand)]
        action: Pattern,
    },
    Exclude {
        #[command(subcommand)]
        action: Pattern,
    },
    State {
        #[command(subcommand)]
        action: Store,
    },
    Database {
        #[command(subcommand)]
        action: Database,
    },
    Config {
        #[command(subcommand)]
        action: Config,
    },
    Cache {
        #[command(subcommand)]
        action: Cache,
    },
    Lsp {
        #[command(subcommand)]
        action: Lsp,
    },
    /// Print eligible file paths, relative to the project where possible.
    Files {
        #[arg(long,conflicts_with_all=["json","jsonl"])]
        null: bool,
        #[command(flatten)]
        walk: search::Walk,
    },
    /// Search eligible files with a smart-case regular expression or literal.
    Grep {
        #[arg(short = 'e', long, allow_hyphen_values = true)]
        pattern: Option<String>,
        #[arg(required_unless_present = "pattern", conflicts_with = "pattern")]
        operand: Option<String>,
        #[arg(short = 'F', long)]
        fixed_strings: bool,
        #[command(flatten)]
        walk: search::Walk,
    },
    /// Generate a completion script for the installed command set.
    Completion {
        shell: clap_complete::Shell,
    },
}
#[derive(Subcommand)]
enum Project {
    Info,
    Root,
}
#[derive(Subcommand)]
enum Scope {
    List,
    Show { name: Option<String> },
    Create { name: String },
    Select { name: String },
    Delete { name: String },
    Enable,
    Disable,
    Toggle,
}
#[derive(Subcommand)]
enum Pattern {
    List,
    Add {
        #[arg(required=true,num_args=1..)]
        items: Vec<String>,
    },
    Remove {
        #[arg(required=true,num_args=1..)]
        items: Vec<String>,
    },
    Clear,
}
#[derive(Subcommand)]
enum Store {
    Read,
    Plan,
    Migrate,
    Rollback,
}
#[derive(Subcommand)]
enum Database {
    List,
    Current,
    Select {
        path: String,
    },
    Clear,
    Prepare {
        #[arg(long)]
        mode: Option<Mode>,
    },
}
#[derive(Clone, Copy, ValueEnum)]
enum Mode {
    Disabled,
    Native,
    Selected,
    Filtered,
}
#[derive(Subcommand)]
enum Config {
    Show,
    Export,
}
#[derive(Subcommand)]
enum Cache {
    Info,
}
#[derive(Subcommand)]
enum Lsp {
    Info,
    ClangdConfig {
        #[arg(long)]
        mode: Option<Mode>,
    },
}

fn state(cli: &Cli, op: &str, data: Value) -> Result<Value> {
    scoper::state::execute(&cli.project_root, op, data, cli.if_version.as_deref())
}
fn prepared(cli: &Cli, mode: Option<Mode>) -> Result<Value> {
    let opts = mode.map_or(
        json!({}),
        |m| json!({"mode":m.to_possible_value().unwrap().get_name()}),
    );
    state(cli, "database.prepare", opts)
}
fn data(cli: &Cli) -> Result<Value> {
    let get = |op| state(cli, op, json!({}));
    match &cli.command {
        Command::Version => Ok(super::version()),
        Command::Project {
            action: Project::Root,
        } => Ok(get("project.info")?["project_root"].clone()),
        Command::Project {
            action: Project::Info,
        } => get("project.info"),
        Command::State { action } => get(match action {
            Store::Read => "state.read",
            Store::Plan => "state.plan",
            Store::Migrate => "state.migrate",
            Store::Rollback => "state.rollback",
        }),
        Command::Scope { action } => match action {
            Scope::List => get("scope.list"),
            Scope::Show { name } => state(cli, "scope.show", json!({"name":name})),
            Scope::Create { name } => state(cli, "scope.create", json!({"name":name})),
            Scope::Select { name } => state(cli, "scope.select", json!({"name":name})),
            Scope::Delete { name } => state(cli, "scope.delete", json!({"name":name})),
            Scope::Enable => get("scope.enable"),
            Scope::Disable => get("scope.disable"),
            Scope::Toggle => get("scope.toggle"),
        },
        Command::Include { action } | Command::Exclude { action } => {
            let kind = if matches!(cli.command, Command::Include { .. }) {
                "include"
            } else {
                "exclude"
            };
            match action {
                Pattern::List => get(&format!("{kind}.list")),
                Pattern::Clear => get(&format!("{kind}.clear")),
                Pattern::Add { items } | Pattern::Remove { items } => {
                    let verb = if matches!(action, Pattern::Add { .. }) {
                        "add"
                    } else {
                        "remove"
                    };
                    state(cli, &format!("{kind}.{verb}"), json!({"items":items}))
                }
            }
        }
        Command::Database { action } => match action {
            Database::Current => get("database.current"),
            Database::List => get("database.list"),
            Database::Select { path } => state(cli, "database.select", json!({"path":path})),
            Database::Clear => get("database.clear"),
            Database::Prepare { mode } => prepared(cli, *mode),
        },
        Command::Config { action } => {
            if matches!(action, Config::Show) {
                Ok(get("project.info")?["config"].clone())
            } else {
                get("config.export")
            }
        }
        Command::Cache { .. } => Ok(json!({"directory":scoper::database::cache()?})),
        Command::Lsp { action: Lsp::Info } => get("database.current"),
        Command::Lsp {
            action: Lsp::ClangdConfig { mode },
        } => {
            let mut p = prepared(cli, *mode)?;
            p["argv_delta"] = json!(
                p["directory"]
                    .as_str()
                    .map(|s| format!("--compile-commands-dir={s}"))
                    .into_iter()
                    .collect::<Vec<_>>()
            );
            Ok(p)
        }
        Command::Status | Command::Doctor => {
            let read = get("state.read")?;
            let mut result = json!({"project_root":read["project_root"],"state_path":read["path"],"version":read["version"],"active":read["state"]["active"],"enabled":read["state"]["enabled"],"database_path":read["state"]["database_path"]});
            if matches!(cli.command, Command::Doctor) {
                result["database"] = get("database.current")?;
                result["cache_directory"] = json!(scoper::database::cache()?);
                result["search_backend"] = json!("embedded ripgrep libraries");
            }
            Ok(result)
        }
        _ => Err(invalid("expected a one-shot data command")),
    }
}

fn ui(cli: &Cli, v: &Value, out: &mut dyn Write) -> io::Result<()> {
    if cli.json {
        return writeln!(out, "{}", json!({"protocol":1,"ok":true,"result":v}));
    }
    if let Some(names) = v["names"].as_array() {
        for name in names {
            writeln!(
                out,
                "{} {}",
                if name == &v["active"] { "*" } else { " " },
                name.as_str().unwrap()
            )?;
        }
    } else if v["persisted"] == true && matches!(cli.command, Command::Database { .. }) {
        if let Some(path) = v["state"]["database_path"].as_str() {
            writeln!(out, "Selected {path}")?;
        } else {
            writeln!(out, "Cleared the saved database selection")?;
        }
    } else if v["persisted"] == true {
        if let Some(items) = v["items"].as_array() {
            for item in items {
                writeln!(
                    out,
                    "{}\t{}",
                    item["item"].as_str().unwrap(),
                    if item["changed"] == true {
                        "updated"
                    } else {
                        "unchanged"
                    }
                )?;
            }
        } else {
            writeln!(
                out,
                "Saved scope {} ({})",
                v["state"]["active"].as_str().unwrap(),
                if v["state"]["enabled"] == true {
                    "enabled"
                } else {
                    "disabled"
                }
            )?;
        }
    } else if let Some(items) = v["items"].as_array() {
        for item in items {
            writeln!(out, "{}", item.as_str().unwrap())?;
        }
    } else if let Some(s) = v.as_str() {
        writeln!(out, "{s}")?;
    } else {
        writeln!(out, "{v:#}")?;
    }
    Ok(())
}

fn run(cli: &Cli, out: &mut dyn Write) -> Result<u8> {
    match &cli.command {
        Command::Api { protocol } => {
            let (v, status) = super::response(*protocol);
            writeln!(out, "{v}").map_err(ioerr)?;
            Ok(status)
        }
        Command::Completion { shell } => {
            let mut script = Vec::new();
            clap_complete::generate(*shell, &mut Cli::command(), "scoper", &mut script);
            if cli.json {
                ui(
                    cli,
                    &json!(String::from_utf8(script).map_err(invalid)?),
                    out,
                )
                .map_err(ioerr)?;
            } else {
                out.write_all(&script).map_err(ioerr)?;
            }
            Ok(0)
        }
        Command::Files { walk, null } => search::run(cli, walk, None, *null, out),
        Command::Grep {
            walk,
            pattern,
            operand,
            fixed_strings,
        } => search::run(
            cli,
            walk,
            Some((
                pattern.as_deref().or(operand.as_deref()).unwrap(),
                *fixed_strings,
            )),
            false,
            out,
        ),
        Command::Version if !cli.json => {
            writeln!(out, "scoper {}", env!("CARGO_PKG_VERSION")).map_err(ioerr)?;
            Ok(0)
        }
        _ => {
            ui(cli, &data(cli)?, out).map_err(ioerr)?;
            Ok(0)
        }
    }
}

pub fn entry() -> u8 {
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() == 1 {
        let _ = Cli::command().print_help();
        return 0;
    }
    let options = &args[..args.iter().position(|a| a == "--").unwrap_or(args.len())];
    let mut jsonl = options.iter().any(|a| a == "--jsonl");
    let mut machine =
        options.iter().any(|a| a == "--json") || options.get(1).is_some_and(|s| s == "api");
    let mut out = io::stdout().lock();
    let err = match Cli::try_parse_from(args) {
        Ok(cli) => {
            machine = cli.json || matches!(cli.command, Command::Api { .. });
            jsonl = match &cli.command {
                Command::Files { walk, .. } | Command::Grep { walk, .. } => walk.jsonl,
                _ => false,
            };
            match run(&cli, &mut out) {
                Ok(status) => return status,
                Err(err) => err,
            }
        }
        Err(e) if e.use_stderr() && (machine || jsonl) => ("usage", e.to_string()),
        Err(e) => {
            let code = e.exit_code() as u8;
            let _ = e.print();
            return code;
        }
    };
    let (code, message) = err;
    if jsonl {
        let _ = writeln!(
            out,
            "{}",
            json!({"protocol":1,"type":"error","error":{"code":code,"message":message}})
        );
    } else if machine {
        let _ = writeln!(
            out,
            "{}",
            json!({"protocol":1,"ok":false,"error":{"code":code,"message":message}})
        );
    } else {
        eprintln!("scoper: {message}");
    }
    super::exit_status(code)
}
