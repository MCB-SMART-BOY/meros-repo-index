//! meros-repo-index: a durable Meros consumer indexing the repository's real
//! Cargo metadata, engineering task registry, specs and test sources into a Core store
//! persisted as CSR and queried through Core's relation primitives.

mod diagnostic;
mod error;
mod model;
mod query;
mod scan;

use std::path::{Path, PathBuf};
use std::{env, io, process::ExitCode};

use crate::diagnostic::{Cli, Report};
use crate::error::{AppResult, Failure, Reason, Role};
use crate::model::{
    Published, STORE_ID, apply_expected, load_state, merge_states, new_state, prepare_output,
    save_state, write_json,
};
use crate::query::{
    check_drift, export_json, query_checks, query_coverage, query_entities, query_relations,
    query_summary, state_counts,
};
use crate::scan::scan_repo;

#[derive(Default)]
struct Flags {
    state: Option<PathBuf>,
    repo: Option<PathBuf>,
    out: Option<PathBuf>,
    positional: Vec<String>,
}

fn parse_flags(args: &[String]) -> AppResult<Flags> {
    let mut flags = Flags::default();
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        let slot = match arg {
            "--state" => &mut flags.state,
            "--repo" => &mut flags.repo,
            "--out" => &mut flags.out,
            "" => return Err(Reason::Usage("empty argument").into()),
            _ if arg.starts_with('-') => {
                return Err(Reason::Usage("unknown option").into());
            }
            _ => {
                flags.positional.push(arg.to_owned());
                index += 1;
                continue;
            }
        };
        if slot.is_some() {
            return Err(Reason::Usage("duplicate option").into());
        }
        let value = args
            .get(index + 1)
            .filter(|v| !v.starts_with("--") && !v.is_empty())
            .ok_or(Reason::Usage("expected an option value"))?;
        *slot = Some(PathBuf::from(value));
        index += 2;
    }
    Ok(flags)
}

fn required_state(flags: &Flags) -> AppResult<&PathBuf> {
    flags
        .state
        .as_ref()
        .ok_or_else(|| Reason::Usage("missing required --state <path>").into())
}

fn repo_path(flags: &Flags) -> AppResult<PathBuf> {
    match &flags.repo {
        Some(path) => Ok(path.clone()),
        None => env::current_dir().map_err(|e| Failure::from(e).at(Role::Repo)),
    }
}

fn update_index(repo: &Path, state: &Path) -> AppResult<(String, bool)> {
    let expected = scan_repo(repo).map_err(|e| e.at(Role::Repo))?;
    let exists =
        prepare_output(state).map_err(|e| Reason::StageOutput.caused_by(e).at(Role::State))?;
    let mut store = if exists {
        load_state(state)?
    } else {
        new_state()?
    };
    let stats = apply_expected(&mut store, &expected).map_err(|e| e.at(Role::State))?;
    let counts = state_counts(&store)?;
    let published = !exists || stats.changed();
    if published {
        save_state(state, &store).map_err(|e| e.at(Role::State))?;
    }
    let receipt = format!(
        "updated state={} store={} revision={} changed={} entities={} facts={} relations={} \
         [+{} ~{} -{} entities; +{} ~{} -{} facts; +{} -{} relations; derived={}]\n",
        state.display(),
        STORE_ID,
        store.revision().as_u64(),
        stats.changed(),
        counts.entities,
        counts.facts,
        counts.relations,
        stats.inserted_entities,
        stats.updated_entities,
        stats.removed_entities,
        stats.inserted_facts,
        stats.updated_facts,
        stats.removed_facts,
        stats.inserted_relations,
        stats.removed_relations,
        stats.derived_relations,
    );
    Ok((receipt, published))
}

const USAGE: &str =
    "usage: meros-repo-index [--diagnostic-format=json] <update|check|query|export-json|merge> ...";

const HELP: &str = "meros-repo-index [--diagnostic-format=json] <command>

  update --state <file> [--repo <dir>]     Create a snapshot or refresh it from the workspace
  check --state <file> [--repo <dir>]      Compare a snapshot with the workspace
  query --state <file> <query>             Read the saved snapshot
  export-json --state <file> --out <file>  Export records to a separate JSON file
  merge <left> <right> --out <new-file>    Combine observations from one workspace

Queries
  summary | coverage | checks | entities [kind] | relations <schema>

Scanning requires Cargo.toml and xtask/tasks.toml in the workspace root.
Check exits 1 for differences or errors. Put --diagnostic-format=json before
the command to distinguish repo_index.drift from errors on stderr.

  -h, --help      Show this help
  -V, --version   Print the installed version
";

fn run(cli: &mut Cli, args: &[String]) -> AppResult<Report> {
    let operation = cli.operation;
    let flags = parse_flags(args)?;
    match operation {
        "update" | "check" => {
            if !flags.positional.is_empty() || flags.out.is_some() {
                return Err(Reason::Usage("expected --state and optional --repo").into());
            }
            let state = required_state(&flags)?;
            let repo = repo_path(&flags)?;
            if operation == "update" {
                let (receipt, changed) = update_index(&repo, state)?;
                return Ok(Report::Saved(
                    receipt,
                    Published {
                        changed: Some(changed),
                        cleanup: None,
                    },
                ));
            }
            let store = load_state(state)?;
            let expected = scan_repo(&repo).map_err(|e| e.at(Role::Repo))?;
            let drift = check_drift(&store, &expected).map_err(|e| e.at(Role::State))?;
            if !drift.is_empty() {
                return Ok(Report::Different(drift));
            }
            let counts = state_counts(&store)?;
            Ok(Report::Data(format!(
                "ok store={} revision={} entities={} facts={} relations={}\n",
                STORE_ID,
                store.revision().as_u64(),
                counts.entities,
                counts.facts,
                counts.relations,
            )))
        }
        "merge" => {
            let ([left, right], Some(out), None, None) =
                (&flags.positional[..], flags.out, flags.repo, flags.state)
            else {
                return Err(
                    Reason::Usage("usage: merge <left.csr> <right.csr> --out <new.csr>").into(),
                );
            };
            let published = merge_states(left.as_ref(), right.as_ref(), &out)?;
            Ok(Report::Saved(
                format!("merged out={}\n", out.display()),
                published,
            ))
        }
        "query" => {
            if flags.out.is_some() || flags.repo.is_some() {
                return Err(Reason::Usage("query accepts only --state and a query").into());
            }
            let state = required_state(&flags)?;
            // Never advise restoring a snapshot until the query itself is valid.
            let mut load = |kind| {
                cli.query = Some(kind);
                load_state(state)
            };
            let args = flags
                .positional
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>();
            let output = match args.as_slice() {
                ["summary"] => query_summary(&load("summary")?),
                ["coverage"] => query_coverage(&*load("coverage")?),
                ["checks"] => query_checks(&*load("checks")?),
                ["entities", kind @ ..] if kind.len() <= 1 => {
                    query_entities(&*load("entities")?, kind.first().copied())
                }
                ["relations", schema] => query_relations(&*load("relations")?, schema),
                _ => return Err(Reason::Usage("usage: query --state <path> summary|coverage|checks|entities [kind]|relations <schema>").into()),
            }.map_err(|e| e.at(Role::State))?;
            Ok(Report::Data(output))
        }
        "export-json" => {
            if !flags.positional.is_empty() || flags.repo.is_some() {
                return Err(Reason::Usage("export-json requires --state and --out").into());
            }
            let state = required_state(&flags)?;
            let out = flags
                .out
                .as_ref()
                .ok_or(Reason::Usage("missing required --out <path>"))?;
            let store = load_state(state)?;
            let value = export_json(&store).map_err(|e| e.at(Role::State))?;
            let mut bytes =
                serde_json::to_vec_pretty(&value).map_err(|e| Reason::Encode.caused_by(e))?;
            bytes.push(b'\n');
            let counts = state_counts(&store)?;
            write_json(state, out, &bytes).map_err(|e| e.at(Role::Out))?;
            Ok(Report::Saved(
                format!(
                    "exported state={} out={} revision={} entities={} facts={} relations={}\n",
                    state.display(),
                    out.display(),
                    store.revision().as_u64(),
                    counts.entities,
                    counts.facts,
                    counts.relations,
                ),
                Published::default(),
            ))
        }
        _ => Err(Reason::Usage(USAGE).into()),
    }
}

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1).peekable();
    let json = args
        .next_if(|arg| arg == "--diagnostic-format=json")
        .is_some();
    let command = args.next();
    let name = command.as_deref().and_then(|arg| arg.to_str());
    let operation = ["update", "check", "query", "merge", "export-json"]
        .into_iter()
        .find(|&operation| name == Some(operation))
        .unwrap_or("cli");
    let mut cli = Cli {
        json,
        operation,
        query: None,
    };
    let result = args
        .map(|arg| {
            arg.into_string()
                .map_err(|_| Reason::Usage("expected UTF-8 arguments").into())
        })
        .collect::<AppResult<Vec<_>>>()
        .and_then(|args| match (name, args.as_slice()) {
            (Some("-h" | "--help"), []) => Ok(Report::Data(HELP.to_owned())),
            (Some("-V" | "--version"), []) => Ok(Report::Data(
                concat!("meros-repo-index ", env!("CARGO_PKG_VERSION"), "\n").to_owned(),
            )),
            _ => run(&mut cli, &args),
        });
    cli.finish(result, io::stdout().lock(), io::stderr().lock())
}

#[cfg(test)]
mod tests;
