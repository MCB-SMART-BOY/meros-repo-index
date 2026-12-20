//! meros-repo-index: a durable Meros consumer indexing the repository's real
//! Cargo metadata, engineering task registry, specs and test sources into a Core store
//! persisted as CSR and queried through Core's relation primitives.

mod model;
mod query;
mod scan;

use std::env;
use std::path::PathBuf;

use crate::model::{
    AppResult, STORE_ID, apply_expected, io_error, load_state, merge_states, new_state,
    require_index_schema, save_state, write_atomic,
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
            _ if arg.starts_with('-') => {
                return Err(io_error(format!("unknown option '{arg}'")));
            }
            _ => {
                flags.positional.push(arg.to_owned());
                index += 1;
                continue;
            }
        };
        let Some(value) = args.get(index + 1) else {
            return Err(io_error(format!("option '{arg}' requires a value")));
        };
        *slot = Some(PathBuf::from(value));
        index += 2;
    }
    Ok(flags)
}

fn required_state(flags: &Flags) -> AppResult<&PathBuf> {
    flags
        .state
        .as_ref()
        .ok_or_else(|| io_error("missing required --state <path>"))
}

fn repo_path(flags: &Flags) -> AppResult<PathBuf> {
    match &flags.repo {
        Some(path) => Ok(path.clone()),
        None => Ok(env::current_dir()?),
    }
}

fn run() -> AppResult<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(command) = args.first() else {
        return Err(io_error(
            "usage: meros-repo-index <update|check|query|export-json|merge> ...",
        ));
    };
    let flags = parse_flags(&args[1..])?;
    match command.as_str() {
        "update" => {
            if !flags.positional.is_empty() {
                return Err(io_error("update accepts no positional arguments"));
            }
            let state = required_state(&flags)?;
            let repo = repo_path(&flags)?;
            let mut store = if state.try_exists()? {
                let store = load_state(state)?;
                require_index_schema(&store)?;
                store
            } else {
                new_state()?
            };
            let expected = scan_repo(&repo)?;
            let stats = apply_expected(&mut store, &expected)?;
            let counts = state_counts(&store)?;
            save_state(state, &store)?;
            println!(
                "updated state={} store={} revision={} changed={} entities={} facts={} relations={} \
                 [+{} ~{} -{} entities; +{} ~{} -{} facts; +{} -{} relations; derived={}]",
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
            Ok(())
        }
        "merge" => {
            let ([left, right], Some(out), None, None) =
                (&flags.positional[..], flags.out, flags.repo, flags.state)
            else {
                return Err(io_error(
                    "usage: merge <left.csr> <right.csr> --out <new.csr>",
                ));
            };
            merge_states(left.as_ref(), right.as_ref(), &out)?;
            println!("merged out={}", out.display());
            Ok(())
        }
        "check" => {
            if !flags.positional.is_empty() {
                return Err(io_error("check accepts no positional arguments"));
            }
            let state = required_state(&flags)?;
            let repo = repo_path(&flags)?;
            let store = load_state(state)?;
            let expected = scan_repo(&repo)?;
            let drift = check_drift(&store, &expected)?;
            if drift.is_empty() {
                let counts = state_counts(&store)?;
                println!(
                    "ok store={} revision={} entities={} facts={} relations={}",
                    STORE_ID,
                    store.revision().as_u64(),
                    counts.entities,
                    counts.facts,
                    counts.relations
                );
                Ok(())
            } else {
                for line in drift {
                    println!("drift: {line}");
                }
                std::process::exit(1);
            }
        }
        "query" => {
            let state = required_state(&flags)?;
            let store = load_state(state)?;
            let Some(kind) = flags.positional.first().map(String::as_str) else {
                return Err(io_error(
                    "usage: query --state <path> summary|coverage|checks|entities [kind]|relations <schema>",
                ));
            };
            let output = match kind {
                "summary" if flags.positional.len() == 1 => query_summary(&store)?,
                "coverage" if flags.positional.len() == 1 => query_coverage(&store)?,
                "checks" if flags.positional.len() == 1 => query_checks(&store)?,
                "entities" if flags.positional.len() <= 2 => {
                    query_entities(&store, flags.positional.get(1).map(String::as_str))?
                }
                "relations" if flags.positional.len() == 2 => {
                    query_relations(&store, &flags.positional[1])?
                }
                _ => {
                    return Err(io_error(
                        "usage: query --state <path> summary|coverage|checks|entities [kind]|relations <schema>",
                    ));
                }
            };
            print!("{output}");
            Ok(())
        }
        "export-json" => {
            if !flags.positional.is_empty() {
                return Err(io_error("export-json accepts no positional arguments"));
            }
            let state = required_state(&flags)?;
            let out = flags
                .out
                .as_ref()
                .ok_or_else(|| io_error("missing required --out <path>"))?;
            let store = load_state(state)?;
            let value = export_json(&store)?;
            let mut bytes = serde_json::to_string_pretty(&value)?.into_bytes();
            bytes.push(b'\n');
            write_atomic(out, &bytes)?;
            let counts = state_counts(&store)?;
            println!(
                "exported state={} out={} revision={} entities={} facts={} relations={}",
                state.display(),
                out.display(),
                store.revision().as_u64(),
                counts.entities,
                counts.facts,
                counts.relations
            );
            Ok(())
        }
        other => Err(io_error(format!("unknown command '{other}'"))),
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("error: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests;
