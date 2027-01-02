//! The `cartoline` binary: argument parsing, logging, the error contract and the exit codes.
//!
//! Start-up stays cheap: clap parses first, `--help` and `--version` exit inside clap, and each
//! command resolves the data folder, starts logging or opens an index only once it runs. There is
//! no async runtime here; `serve`, `open` and `mcp --http` bring their own when they land.

mod adapters;
mod agents;
mod ai;
mod app;
mod ask;
mod check;
mod doctor;
mod hooks;
mod init;
mod link;
mod mcp;
mod output;
mod report;
mod schedule;
mod scip;
mod status;
mod summarize;
mod sync;
mod update;
mod verify;

use std::path::{Path, PathBuf};
use std::process::ExitCode as ProcessExit;

use cartoline_core::{ExitCode, Report, failure, logging, paths};
use cartoline_facts::FactCache;
use cartoline_facts::cache::create_private_dir;
use clap::{Args, FromArgMatches, Parser, Subcommand, ValueEnum};
// Linked now so the binary's dependency graph is fixed; used later in phase 1.
use cartoline_query as _;
use serde_json::json;

use crate::output::Out;

/// SRV-31: glibc's malloc gives threads their own arenas (up to 8 per core) and keeps freed
/// memory in each. `serve` runs syncs and reads on tokio's blocking threads, so on remotion its
/// heap climbed ~35 MB per sync for the first ~30 syncs (0.6 GB to 1.9 GB on 4 cores); with
/// MALLOC_ARENA_MAX=2 it stayed flat, so it was retention, not a leak. Under mimalloc the heap
/// holds at 0.4 to 0.76 GB over 90 syncs, reads run ~20% faster, and a cold index is faster too.
///
/// That left the C code's heap (SQLite's page caches and schemas, tree-sitter's trees) in glibc's
/// arenas, where it crept ~5 MB a minute under the soak; on glibc the `override` feature (see
/// Cargo.toml) gives mimalloc malloc and free too. And mimalloc built with `no_thp` doesn't ask
/// for transparent huge pages: on a runner with THP in madvise mode, 60 to 320 MB of the heap sat
/// in huge pages that stay resident whole however little of them is in use.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[derive(Parser)]
#[command(
    name = "cartoline",
    // Usage lines say `cartoline`, what people type, not argv[0] (`cartoline.exe` on Windows).
    bin_name = "cartoline",
    version,
    about = "A codebase map with history.",
    after_help = "Every command takes [dir], the current folder by default. Exit codes: 0 done, \
                  1 failed, 2 bad arguments or no workspace, 3 `status --check` found a repo behind."
)]
struct Cli {
    #[command(flatten)]
    global: Global,
    #[command(subcommand)]
    command: Command,
}

#[derive(Args)]
struct Global {
    /// The .code-workspace file to use instead of finding one.
    #[arg(long, global = true, value_name = "FILE")]
    workspace: Option<PathBuf>,
    /// Print one JSON object, {"schema":1,…}, on stdout.
    #[arg(long, global = true)]
    json: bool,
    /// Print nothing but errors.
    #[arg(short, long, global = true)]
    quiet: bool,
    /// No colour, as NO_COLOR does.
    #[arg(long, global = true)]
    no_color: bool,
    /// Answer yes to every question; needed for destructive commands without a terminal.
    #[arg(short, long, global = true)]
    yes: bool,
    /// More output on stderr: -v info, -vv debug, -vvv trace.
    #[arg(short, long, action = clap::ArgAction::Count, global = true)]
    verbose: u8,
}

/// The folder a command works on, as the last positional argument (clig.dev). A command run
/// inside any repo of a workspace finds the workspace. `--dir` is the older spelling, kept hidden
/// so scripts keep working; it is also the way to name a folder after an optional positional of
/// the command's own (`open`, `ask`, `impact`, `verify`, `tool`).
#[derive(Args)]
struct Dir {
    /// The folder to work on [default: the current folder].
    dir: Option<PathBuf>,
    #[arg(long = "dir", value_name = "DIR", hide = true, conflicts_with = "dir")]
    dir_flag: Option<PathBuf>,
}

impl Dir {
    /// The folder named, or the current one.
    fn or_cwd(self) -> PathBuf {
        self.dir
            .or(self.dir_flag)
            .unwrap_or_else(|| PathBuf::from("."))
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum SchemaFile {
    /// cartoline.yaml.
    Manifest,
    /// cartoline.overrides.yaml.
    Overrides,
    /// config.toml in the data folder.
    Config,
    /// providers.toml in the data folder.
    Providers,
    /// A subprocess adapter's adapter.toml.
    Adapter,
}

#[derive(Subcommand)]
enum McpAction {
    /// Print the token --http clients send as a bearer token (made on first use).
    Token {
        /// Replace the token; clients using the old one are refused from the next request.
        #[arg(long)]
        rotate: bool,
    },
}

#[derive(Subcommand)]
enum ScipCommand {
    /// Attach a SCIP index (from scip-typescript, scip-go and others) to the repo's files.
    Import {
        /// The index.scip an indexer wrote.
        file: PathBuf,
        /// The repo of the workspace the documents belong to.
        #[arg(long)]
        repo: String,
        /// The commit whose tree the paths are looked up in [default: the indexed HEAD].
        #[arg(long)]
        commit: Option<String>,
        /// The folder to work on [default: the current folder].
        #[arg(long = "dir", value_name = "DIR")]
        dir: Option<PathBuf>,
    },
    /// Write the map's symbols and calls as a SCIP index.
    Export {
        /// The repo of the workspace to export.
        #[arg(long)]
        repo: String,
        /// A commit, a date or now [default: now].
        #[arg(long)]
        at: Option<String>,
        /// Where to write the index.
        #[arg(short, long, value_name = "FILE")]
        out: PathBuf,
        /// The folder to work on [default: the current folder].
        #[arg(long = "dir", value_name = "DIR")]
        dir: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum AiCommand {
    /// List the model providers, built in and from providers.toml, with whether a key is saved or
    /// an installed agent is ready.
    Providers,
    /// Save or remove a provider's key.
    #[command(subcommand)]
    Key(KeyCommand),
    /// Check a provider's address and key without sending a request.
    Test {
        /// A provider id from `ai providers`.
        provider: String,
    },
}

#[derive(Subcommand)]
enum KeyCommand {
    /// Save a key, read from stdin (never from an argument).
    Set { provider: String },
    /// Remove a saved key.
    Rm { provider: String },
}

#[derive(Clone, Copy, ValueEnum)]
enum Setup {
    Install,
    Remove,
    Status,
}

#[derive(Clone, Copy, ValueEnum)]
enum Schedule {
    Hourly,
    Off,
    Status,
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Md,
    Json,
}

// ponytail: the flags of commands that print "not built yet" are parsed and never read. Each
// command's plan item reads them; drop this allow when the last one lands.
#[allow(dead_code)]
#[derive(Subcommand)]
enum Command {
    // First index and keeping it current.
    /// Find the workspace, write cartoline.yaml, build the first index.
    Init {
        #[command(flatten)]
        dir: Dir,
        /// Write the manifest only; don't index.
        #[arg(long)]
        no_index: bool,
        /// Also install the git hooks.
        #[arg(long)]
        hooks: bool,
        /// Also set up the coding agents found on this machine.
        #[arg(long)]
        agents: bool,
    },
    /// Index the commits added since the last run.
    Sync {
        #[command(flatten)]
        dir: Dir,
        /// Fetch each repo's remote first.
        // The background child is a plain `sync --quiet`: refused together rather than dropped.
        #[arg(long, conflicts_with = "background")]
        fetch: bool,
        /// Wait for a sync that is already running.
        #[arg(long, conflicts_with = "background")]
        wait: bool,
        /// Run in the background and return at once.
        #[arg(long)]
        background: bool,
        /// Every registered workspace, one after another (what the hourly schedule runs).
        #[arg(long, conflicts_with_all = ["background", "dir"])]
        all_workspaces: bool,
        /// Run an approved subprocess adapter with no sandbox, on a system that has none.
        #[arg(long, conflicts_with = "background")]
        unsandboxed_adapters: bool,
        /// The git hook's arguments (IDX-26): a file checkout or a rebase in progress starts
        /// nothing.
        #[arg(long, hide = true, requires = "background", value_name = "ARGS")]
        hook_args: Option<String>,
    },
    /// List, allow or deny the subprocess adapters cartoline.yaml names; `guide` explains them.
    // Hidden: help lists the seventeen commands of the spec's section 4.
    #[command(hide = true)]
    Adapters {
        action: adapters::Action,
        /// The adapter's name, for allow and deny.
        name: Option<String>,
        /// The folder to work on [default: the current folder].
        #[arg(long = "dir", value_name = "DIR")]
        dir: Option<PathBuf>,
    },
    /// Each repo's indexed commit, its HEAD and how far behind it is.
    Status {
        #[command(flatten)]
        dir: Dir,
        /// Exit 3 when any repo is behind.
        #[arg(long)]
        check: bool,
        /// One line with counts and fixed words only, for a session-start hook.
        #[arg(long)]
        line: bool,
        /// List every import that didn't resolve, with its file and line.
        #[arg(long, conflicts_with = "line")]
        unresolved: bool,
    },
    /// Index one repository's history (temporary single-repo form, IDX-07).
    Index {
        #[command(flatten)]
        dir: Dir,
        /// Build the index again from nothing, then rename it into place.
        #[arg(long)]
        rebuild: bool,
        /// Where to write the index [default: <data>/workspaces/<id>/index.cartoline].
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
    },
    /// Compare fact hashes with another index or the manifest.
    Verify {
        /// The other index.
        other: Option<PathBuf>,
        /// Compare with the committed manifest instead.
        #[arg(long, conflicts_with = "other")]
        manifest: bool,
        #[command(flatten)]
        dir: Dir,
    },

    // Optional ways to stay current.
    /// Install, remove or show the git hooks that sync after each commit.
    Hooks {
        action: Setup,
        #[command(flatten)]
        dir: Dir,
    },
    /// Sync every workspace hourly, or stop doing so.
    Schedule { action: Schedule },

    // Reading the map.
    /// Serve the app on 127.0.0.1 and open it in the browser.
    Open {
        /// A cartoline:// link to open at.
        #[arg(conflicts_with_all = ["register_scheme", "unregister_scheme"])]
        link: Option<String>,
        /// Make cartoline:// links open here (a .desktop file on Linux, HKCU on Windows).
        #[arg(long, conflicts_with = "unregister_scheme")]
        register_scheme: bool,
        /// Undo --register-scheme.
        #[arg(long)]
        unregister_scheme: bool,
        #[command(flatten)]
        dir: Dir,
    },
    /// Run the MCP server over stdio, or over loopback HTTP with --http.
    Mcp {
        #[command(subcommand)]
        action: Option<McpAction>,
        #[command(flatten)]
        dir: Dir,
        /// Listen on 127.0.0.1 only, with Host, Origin and bearer-token checks (opt-in).
        #[arg(long)]
        http: bool,
        /// The port for --http [default: a random free port, written to mcp.json].
        #[arg(long, requires = "http", value_name = "N")]
        port: Option<u16>,
        /// List the tools and exit.
        #[arg(long)]
        list: bool,
    },
    /// Run one MCP tool and print its JSON result.
    Tool {
        /// The tool's name.
        name: String,
        /// The tool's arguments, as JSON [default: read from stdin].
        args: Option<String>,
        /// Print the structured JSON, or the Markdown an agent reads.
        #[arg(long, value_enum, default_value = "json")]
        format: Format,
        #[command(flatten)]
        dir: Dir,
    },
    /// What a branch, a commit range, some paths or your uncommitted changes would affect.
    Impact {
        /// A branch, tag or commit, or a range such as `abc123..`.
        #[arg(
            name = "ref",
            required_unless_present_any = ["working_tree", "since", "path"],
            conflicts_with_all = ["working_tree", "since", "path"]
        )]
        reference: Option<String>,
        /// Use the uncommitted changes. Nothing is written to the index.
        #[arg(long, conflicts_with_all = ["since", "path"])]
        working_tree: bool,
        /// Use what changed after this commit or date on the indexed branch.
        #[arg(long, conflicts_with = "path")]
        since: Option<String>,
        /// Use these files or nodes (repeat the flag for more).
        #[arg(long = "path")]
        path: Vec<String>,
        /// Rows per page, 1 to 200 [default: 50].
        #[arg(long)]
        limit: Option<u32>,
        /// Continue from the cursor a truncated answer printed.
        #[arg(long)]
        cursor: Option<String>,
        /// Wait for a sync to finish first.
        #[arg(long)]
        wait: bool,
        /// Output format.
        #[arg(long, value_enum, default_value = "md")]
        format: Format,
        #[command(flatten)]
        dir: Dir,
    },
    /// Fail on stale corrections or broken architecture rules.
    Check {
        #[command(flatten)]
        dir: Dir,
        /// Write cartoline.baseline.json: accept the rule violations there are now.
        #[arg(long)]
        update_baseline: bool,
    },
    /// Ask the map a question.
    Ask {
        /// The question.
        #[arg(required_unless_present_any = ["history", "forget"])]
        question: Option<String>,
        /// Answer as of this date or commit.
        #[arg(long)]
        at: Option<String>,
        /// Show past questions.
        #[arg(long)]
        history: bool,
        /// Delete your Ask history.
        #[arg(long)]
        forget: bool,
        /// Ask this model. Its key comes from the key store or the environment, never a flag.
        #[arg(long, conflicts_with = "no_model")]
        model: Option<String>,
        /// Pack more of the map into the question.
        #[arg(long, conflicts_with = "no_model")]
        ultra: bool,
        /// Answer from the graph alone, with no model.
        #[arg(long)]
        no_model: bool,
        /// Continue this thread.
        #[arg(long, value_name = "ID")]
        thread: Option<String>,
        #[command(flatten)]
        dir: Dir,
    },

    /// Have a model write a short description of each service and module (off by default).
    Summarize {
        /// Also write one for every file.
        #[arg(long)]
        files: bool,
        #[command(flatten)]
        dir: Dir,
    },

    /// The model providers Ask can use.
    #[command(subcommand)]
    Ai(AiCommand),

    // Agents, health and cleanup.
    /// Write MCP config for the coding agents on this machine.
    Agents {
        action: Setup,
        /// In the project instead of at user level.
        #[arg(long)]
        project: bool,
        /// In each repo.
        #[arg(long)]
        per_repo: bool,
        /// In a file the team commits.
        #[arg(long)]
        shared: bool,
        #[command(flatten)]
        dir: Dir,
    },
    /// Check the setup and print the command that fixes each problem.
    Doctor {
        #[command(flatten)]
        dir: Dir,
        /// Run the fixes that can be undone.
        #[arg(long)]
        fix: bool,
    },
    /// Write a report of the last failure, with paths and code removed. Nothing is sent.
    Report {
        #[command(flatten)]
        dir: Dir,
    },
    /// Ask the release feed whether a newer version exists and print how to install it (SRV-30).
    // Hidden like `schema`: help lists the spec's section 4 commands (the test below pins them).
    #[command(hide = true)]
    Update {
        /// Make the one request. It never downloads or replaces anything.
        #[arg(long, required = true)]
        check: bool,
    },
    /// Print the JSON Schema of a file Cartoline reads: cartoline.yaml by default (HD-14, HD-15).
    // Hidden: help lists the spec's commands, and this one feeds the docs generator.
    #[command(hide = true)]
    Schema {
        /// Which file's schema [default: manifest].
        #[arg(value_enum, default_value = "manifest")]
        file: SchemaFile,
    },
    /// Delete the cache, or with --all the index too.
    Clean {
        #[command(flatten)]
        dir: Dir,
        /// The parse cache.
        #[arg(long)]
        cache: bool,
        /// The cache and the index.
        #[arg(long)]
        all: bool,
    },

    /// Import a SCIP index into the map, or export the map as one (XS-27).
    // Hidden: help lists the seventeen commands of the spec's section 4, and these two aren't in it.
    #[command(hide = true, subcommand)]
    Scip(ScipCommand),

    /// Print where Cartoline keeps its data (B1).
    #[command(hide = true)]
    Paths,
    /// Serve the app without opening a browser; prints the address (SRV-05).
    #[command(hide = true)]
    Serve {
        /// A loopback address or localhost [default: 127.0.0.1].
        #[arg(long)]
        host: Option<String>,
        /// The port [default: the last one, when free].
        #[arg(long)]
        port: Option<u16>,
        /// Serve this data folder instead, for front-end work (debug builds, HD-04). Make one
        /// with `cargo run -p cartoline-fixtures --example fixture-home -- <dir>`.
        #[cfg(debug_assertions)]
        #[arg(long, value_name = "DIR")]
        fixture: Option<PathBuf>,
    },
}

fn main() -> ProcessExit {
    // Clap prints usage errors and exits 2 (E2), or prints --help and --version and exits 0,
    // before anything else runs.
    let matches = <Cli as clap::CommandFactory>::command().get_matches();
    let name = matches.subcommand_name().unwrap_or_default().to_owned();
    let cli = Cli::from_arg_matches(&matches).unwrap_or_else(|e| e.exit());
    let out = Out::new(cli.global.json, cli.global.quiet, cli.global.no_color);
    // SRV-25: a panic or a failed command leaves a record for `cartoline report`.
    failure::install_panic_hook();
    cartoline_core::fault::init(); // HD-08: reads FAILPOINTS; nothing without the feature
    failure::begin(&name, &report_roots());
    let code = match run(cli, &out, &name) {
        Ok(()) => ExitCode::Ok,
        Err(report) => {
            if name != "report"
                && report.exit_code == ExitCode::Error
                && let Ok(data) = paths::data_dir()
            {
                let _ = failure::record_error(&data, &[report.what.clone(), report.why.clone()]);
            }
            out.error(&report);
            report.exit_code
        }
    };
    ProcessExit::from(code as u8)
}

/// The folders named on the command line, then the current one: `<repo-1>`, `<repo-2>` in a report.
fn report_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .filter_map(|p| p.canonicalize().ok())
        .collect();
    roots.extend(std::env::current_dir().ok());
    let mut seen = Vec::new();
    roots.retain(|r| {
        let new = !seen.contains(r);
        seen.push(r.clone());
        new
    });
    roots
}

fn run(cli: Cli, out: &Out, name: &str) -> Result<(), Report> {
    let g = cli.global;
    match cli.command {
        Command::Paths => {
            let data = data_dir()?;
            out.print(
                &format!(
                    "data       {}\nfacts      {}\nworkspaces {}",
                    data.shown(),
                    paths::facts_cache(&data).shown(),
                    data.join("workspaces").shown()
                ),
                json!({
                    "data": lossy(&data),
                    "facts": lossy(&paths::facts_cache(&data)),
                    "workspaces": lossy(&data.join("workspaces")),
                }),
            );
        }
        Command::Status {
            dir,
            check,
            line,
            unresolved,
        } => {
            status::run(out, &named(&g, dir.or_cwd()), check, line, unresolved)?;
        }
        Command::Index {
            dir,
            rebuild,
            out: file,
        } => {
            index(out, &dir.or_cwd(), file, rebuild, &g)?;
        }
        Command::Init {
            dir,
            no_index,
            hooks: false,
            agents: false,
        } => init::run(out, &dir.or_cwd(), no_index, &g)?,
        Command::Verify {
            other,
            manifest: false,
            dir,
        } => verify::run(out, &named(&g, dir.or_cwd()), other.as_deref())?,
        Command::Open {
            register_scheme: true,
            ..
        } => app::scheme(out, true)?,
        Command::Open {
            unregister_scheme: true,
            ..
        } => app::scheme(out, false)?,
        Command::Open { link, .. } => app::open(out, &g, link.as_deref())?,
        #[cfg(debug_assertions)]
        Command::Serve {
            host,
            port,
            fixture,
        } => app::serve(out, &g, host, port, fixture)?,
        #[cfg(not(debug_assertions))]
        Command::Serve { host, port } => app::serve(out, &g, host, port, None)?,
        Command::Sync {
            dir,
            fetch,
            wait,
            background,
            all_workspaces,
            unsandboxed_adapters,
            hook_args,
        } => sync::run(
            out,
            &named(&g, dir.or_cwd()),
            sync::Flags {
                fetch,
                wait,
                background,
                all_workspaces,
                unsandboxed_adapters,
                hook_args,
            },
            &g,
        )?,
        Command::Adapters { action, name, dir } => adapters::run(
            out,
            &named(&g, dir.unwrap_or_else(|| PathBuf::from("."))),
            action,
            name,
        )?,
        Command::Hooks { action, dir } => hooks::run(out, &named(&g, dir.or_cwd()), action)?,
        Command::Schedule { action } => schedule::run(out, action)?,
        Command::Mcp {
            action: Some(McpAction::Token { rotate }),
            ..
        } => mcp::token(out, rotate)?,
        Command::Mcp {
            list: true,
            http: false,
            ..
        } => mcp::list(out),
        Command::Mcp {
            dir,
            http: true,
            port,
            ..
        } => mcp::serve_http(&dir.or_cwd(), port, g.verbose)?,
        Command::Mcp {
            dir,
            http: false,
            list: false,
            ..
        } => mcp::serve(&dir.or_cwd(), g.verbose)?,
        Command::Tool {
            name,
            args,
            format,
            dir,
        } => mcp::tool(&name, args, format, &dir.or_cwd())?,
        Command::Impact {
            reference,
            working_tree,
            since,
            path,
            limit,
            cursor,
            wait: _,
            format,
            dir,
        } => mcp::impact(
            mcp::ImpactOpts {
                reference,
                working_tree,
                since,
                paths: path,
                limit,
                cursor,
            },
            format,
            &dir.or_cwd(),
        )?,
        Command::Agents {
            action,
            project,
            per_repo,
            shared,
            dir,
        } => agents::run(
            out,
            &named(&g, dir.or_cwd()),
            action,
            cartoline_server::agents::Scope {
                project,
                per_repo,
                shared,
            },
            g.yes,
        )?,
        Command::Check {
            dir,
            update_baseline,
        } => check::run(out, &named(&g, dir.or_cwd()), update_baseline)?,
        Command::Scip(ScipCommand::Import {
            file,
            repo,
            commit,
            dir,
        }) => scip::import(
            out,
            &named(&g, dir.unwrap_or_else(|| PathBuf::from("."))),
            &file,
            &repo,
            commit.as_deref(),
        )?,
        Command::Scip(ScipCommand::Export {
            repo,
            at,
            out: file,
            dir,
        }) => scip::export(
            out,
            &named(&g, dir.unwrap_or_else(|| PathBuf::from("."))),
            &repo,
            at.as_deref(),
            &file,
        )?,
        Command::Ask {
            question,
            at,
            history,
            forget,
            model,
            ultra,
            no_model,
            thread,
            dir,
        } => ask::run(
            out,
            &named(&g, dir.or_cwd()),
            ask::Opts {
                question,
                at,
                history,
                forget,
                yes: g.yes,
                model,
                ultra,
                no_model,
                thread,
            },
        )?,
        Command::Summarize { files, dir } => summarize::run(out, &named(&g, dir.or_cwd()), files)?,
        Command::Ai(c) => ai::run(out, c)?,
        Command::Doctor { dir, fix } => doctor::run(out, &named(&g, dir.or_cwd()), fix)?,
        Command::Report { .. } => report::run(out)?,
        Command::Update { .. } => update::run(out)?,
        Command::Schema { file } => {
            use std::io::Write;
            let s = match file {
                SchemaFile::Manifest => cartoline_discovery::manifest::schema_json(),
                SchemaFile::Overrides => cartoline_discovery::overrides::schema_json(),
                SchemaFile::Config => cartoline_discovery::config::schema_json(),
                SchemaFile::Providers => {
                    let v = cartoline_server::ai::registry::schema();
                    serde_json::to_string_pretty(&v).expect("a schema serialises") + "\n"
                }
                SchemaFile::Adapter => cartoline_facts::adapters::subprocess::schema_json(),
            };
            // A closed pipe (`| head`) is the reader's choice, not a failure.
            let _ = std::io::stdout().write_all(s.as_bytes());
        }
        _ => return Err(not_built(name)),
    }
    Ok(())
}

/// The folder whose workspace `status`, `sync` and `verify` act on. `--workspace FILE` names it by
/// its .code-workspace file, beside which init wrote cartoline.yaml (C5), and wins over [dir].
fn named(g: &Global, dir: PathBuf) -> PathBuf {
    match g
        .workspace
        .as_deref()
        .map(|f| f.parent().unwrap_or(Path::new("")))
    {
        Some(p) if p.as_os_str().is_empty() => PathBuf::from("."),
        Some(p) => p.to_owned(),
        None => dir,
    }
}

fn not_built(name: &str) -> Report {
    Report {
        what: format!("`cartoline {name}` is not built yet"),
        why: "this early build registers every command, but only some of them work".into(),
        action: "run `cartoline index <dir>` to index one repository".into(),
        exit_code: ExitCode::Error,
    }
}

/// A path for JSON. serde_json would refuse a path that isn't UTF-8.
fn lossy(p: &Path) -> String {
    dunce::simplified(p).to_string_lossy().into_owned()
}

/// A path as the user knows it. On Windows `canonicalize` gives verbatim paths (`\\?\C:\…`), which
/// work but read as noise; the prefix is dropped where that names the same file. Display only:
/// stored and compared paths keep their canonical form.
pub(crate) trait Shown {
    fn shown(&self) -> std::path::Display<'_>;
}

impl Shown for Path {
    fn shown(&self) -> std::path::Display<'_> {
        dunce::simplified(self).display()
    }
}

fn data_dir() -> Result<PathBuf, Report> {
    paths::data_dir().map_err(|e| Report::from_error(&e))
}

/// Where the temporary single-repo index of `repo` lives (until the registry, IDX-11).
fn default_index(data: &Path, repo: &Path) -> PathBuf {
    paths::workspace_dir(data, &cartoline_index::workspace_id(repo)).join("index.cartoline")
}

fn io_report(what: String, e: std::io::Error) -> Report {
    Report {
        what,
        why: e.to_string(),
        action: "check the folder's permissions and the free disk space".into(),
        exit_code: ExitCode::Error,
    }
}

fn index(
    out: &Out,
    repo: &Path,
    file: Option<PathBuf>,
    rebuild: bool,
    g: &Global,
) -> Result<(), Report> {
    let data = data_dir()?;
    let _guard = logging::init(&data.join("logs"), g.verbose).ok();
    let target = file.unwrap_or_else(|| default_index(&data, repo));
    if let Some(dir) = target.parent().filter(|d| !d.as_os_str().is_empty()) {
        create_private_dir(dir)
            .map_err(|e| io_report(format!("can't create {}", dir.shown()), e))?;
    }
    // A rebuild builds beside the old file under the writer lock and renames it into place, so the
    // old index stays readable until the new one is complete (B2, IDX-16).
    let rebuild = rebuild && target.exists();
    if rebuild {
        // --rebuild replaces an index, never another program's file: one that isn't an index is
        // refused here, before the lock file and the rename touch anything beside it.
        if let Err(cartoline_store::StoreError::NotAnIndex { .. }) =
            cartoline_store::Index::open_read(&target)
        {
            return Err(Report {
                what: format!("{} isn't a Cartoline index", target.shown()),
                why: "--rebuild replaces only an index; this file belongs to something else".into(),
                action: "choose another --out path, or move that file away first".into(),
                exit_code: ExitCode::Error,
            });
        }
        out.confirm(&format!("Rebuild {} from nothing?", target.shown()), g.yes)?;
    }
    let cache_path = paths::facts_cache(&data);
    let mut cache = FactCache::open(&cache_path).map_err(|e| Report {
        what: format!("can't open the fact cache at {}", cache_path.shown()),
        why: e.to_string(),
        action: format!("delete {}; it is only a cache", cache_path.shown()),
        exit_code: ExitCode::Error,
    })?;
    let workers = cartoline_index::default_workers();
    let s = if rebuild {
        let dir = target.parent().unwrap_or(Path::new("."));
        let lock = cartoline_store::writer::WriterLock::try_acquire(dir)
            .map_err(|e| io_report(format!("can't lock {}", dir.shown()), e))?
            .ok_or_else(|| Report {
                what: format!("{} is being written by another process", target.shown()),
                why: "only one writer at a time (IDX-13)".into(),
                action: "wait for it to finish, then run the rebuild again".into(),
                exit_code: ExitCode::Error,
            })?;
        cartoline_index::rebuild_single(&lock, repo, None, &target, &mut cache, workers)
    } else {
        cartoline_index::build_single(repo, None, &target, &mut cache, workers)
    }
    .map_err(|e| Report::from_error(&e))?;
    out.print(
        &format!(
            "indexed {} commits into {}\n\
             {} links, {} intervals ({} open at head), {} resolutions\n\
             {} blobs: {} parsed, {} from the cache, {} skipped\n\
             {} ms (walk {}, extract {}, replay and write {})",
            s.steps,
            target.shown(),
            s.links,
            s.intervals,
            s.open_at_head,
            s.resolutions,
            s.extract.blobs,
            s.extract.parsed,
            s.extract.from_cache,
            s.extract.skipped,
            s.total_ms,
            s.walk_ms,
            s.extract_ms,
            s.replay_ms
        ),
        json!({
            "index": lossy(&target),
            "commits": s.steps,
            "links": s.links,
            "intervals": s.intervals,
            "open_at_head": s.open_at_head,
            "resolutions": s.resolutions,
            "blobs": { "total": s.extract.blobs, "parsed": s.extract.parsed,
                       "from_cache": s.extract.from_cache, "skipped": s.extract.skipped },
            "ms": { "total": s.total_ms, "walk": s.walk_ms, "extract": s.extract_ms,
                    "replay": s.replay_ms },
        }),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::{Shown, lossy};

    /// Windows' `canonicalize` gives `\\?\C:\…`; the user sees `C:\…`. Other paths are shown as
    /// they are.
    #[test]
    fn verbatim_paths_are_shown_without_their_prefix() {
        let plain = std::path::Path::new("some/where");
        assert_eq!(plain.shown().to_string(), "some/where");
        let dir = tempfile::tempdir().unwrap();
        let canon = std::fs::canonicalize(dir.path()).unwrap();
        for shown in [canon.shown().to_string(), lossy(&canon)] {
            assert!(!shown.starts_with(r"\\?\"), "{shown}");
            assert_eq!(std::fs::canonicalize(&shown).unwrap(), canon);
        }
        #[cfg(windows)]
        {
            assert!(canon.to_string_lossy().starts_with(r"\\?\"), "{canon:?}");
            let v = std::path::Path::new(r"\\?\C:\Users\me\repo");
            assert_eq!(v.shown().to_string(), r"C:\Users\me\repo");
            assert_eq!(lossy(v), r"C:\Users\me\repo");
        }
    }

    #[test]
    fn help_lists_the_commands_of_spec_section_4_ai_and_summarize() {
        let visible: Vec<_> = super::Cli::command()
            .get_subcommands()
            .filter(|c| !c.is_hide_set())
            .map(|c| c.get_name().to_owned())
            .collect();
        assert_eq!(
            visible,
            [
                "init",
                "sync",
                "status",
                "index",
                "verify",
                "hooks",
                "schedule",
                "open",
                "mcp",
                "tool",
                "impact",
                "check",
                "ask",
                "summarize",
                "ai",
                "agents",
                "doctor",
                "report",
                "clean"
            ]
        );
    }

    #[test]
    fn the_cli_definition_is_consistent() {
        super::Cli::command().debug_assert();
    }
}
