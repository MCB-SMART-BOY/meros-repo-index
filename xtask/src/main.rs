use std::env;
use std::fs;
use std::io::{Error, Result};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const PRODUCT: &str = "meros-repo-index";

fn workspace_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask is a member of the repository workspace")
}

fn cargo(args: &[&str]) -> Result<()> {
    run(Command::new("cargo")
        .current_dir(workspace_root())
        .args(args))
}

const HELP: &str = "cargo xtask <task>
  build          build the locked CLI
  check          check all locked targets
  test           run locked workspace tests
  quick          check formatting, Clippy, tests and smoke
  ci             resolve the full locked development graph and run quick
  package        verify the release package against published dependencies
  release-check  require a clean Git tree, run quick and dry-run publication
  smoke          check the CLI on a disposable pair of sample workspaces
  replay --repo <path> --before <ref> --after <ref> [--bin <file>] [--out <new-dir>] [--libmeros <repo>]
                 check two local Meros revisions with conflicting facts";

fn main() {
    if let Err(error) = dispatch() {
        eprintln!("xtask: {error}");
        std::process::exit(1);
    }
}

fn dispatch() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        [] | ["help" | "--help" | "-h"] => {
            println!("{HELP}");
            Ok(())
        }
        ["build"] => cargo(&["build", "--locked", "--package", PRODUCT]),
        ["check"] => cargo(&["check", "--locked", "--workspace", "--all-targets"]),
        ["test"] => cargo(&["test", "--locked", "--workspace"]),
        ["quick"] => quick(),
        ["ci"] => {
            run(Command::new("cargo")
                .current_dir(workspace_root())
                .args(["metadata", "--locked", "--format-version", "1"])
                .stdout(Stdio::null()))?;
            quick()
        }
        ["package"] => cargo(&["package", "--package", PRODUCT, "--locked"]),
        ["release-check"] => {
            let status = Command::new("git")
                .current_dir(workspace_root())
                .args(["status", "--porcelain", "--untracked-files=normal"])
                .output()?;
            if !status.status.success() || !status.stdout.is_empty() {
                return Err(Error::other("release-check requires a clean Git tree"));
            }
            quick()?;
            cargo(&["publish", "--package", PRODUCT, "--dry-run", "--locked"])
        }
        ["smoke"] => replay(None, &[]),
        [
            "replay",
            "--repo",
            repo,
            "--before",
            before,
            "--after",
            after,
            options @ ..,
        ] => replay(Some((repo, before, after)), options),
        _ => Err(Error::other(HELP)),
    }
}

fn run(cmd: &mut Command) -> Result<()> {
    let status = cmd.status()?;
    if !status.success() {
        return Err(Error::other(format!("process failed ({status})")));
    }
    Ok(())
}

fn quick() -> Result<()> {
    cargo(&["fmt", "--all", "--check"])?;
    cargo(&[
        "clippy",
        "--workspace",
        "--locked",
        "--all-targets",
        "--",
        "-D",
        "warnings",
    ])?;
    cargo(&["test", "--workspace", "--locked"])?;
    replay(None, &[])
}

#[derive(Default)]
struct Options {
    binary: Option<PathBuf>,
    out: Option<PathBuf>,
    libmeros: Option<PathBuf>,
}

fn parse_options(args: &[&str]) -> Result<Options> {
    let mut options = Options::default();
    for pair in args.chunks(2) {
        let [flag, value] = pair else {
            return Err(Error::other(HELP));
        };
        if value.is_empty() || value.starts_with("--") {
            return Err(Error::other(HELP));
        }
        match *flag {
            "--bin" if options.binary.is_none() => {
                let file = std::path::absolute(value)?;
                if !file.is_file() {
                    return Err(Error::other("--bin must be a file"));
                }
                options.binary = Some(file);
            }
            "--out" if options.out.is_none() => options.out = Some(PathBuf::from(value)),
            "--libmeros" if options.libmeros.is_none() => {
                options.libmeros = Some(PathBuf::from(value));
            }
            _ => return Err(Error::other(HELP)),
        }
    }
    Ok(options)
}

fn replay(source: Option<(&str, &str, &str)>, args: &[&str]) -> Result<()> {
    let options = parse_options(args)?;
    let dir = std::path::absolute(env::temp_dir())?
        .join(format!("meros-repo-index-replay-{}", std::process::id()));
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&dir)?;
    let result = check_pair(
        &dir,
        options.binary.as_deref(),
        |path, first| match source {
            Some((repo, before, after)) => {
                // Some development revisions used a sibling path dependency.
                if first && let Some(repo) = options.libmeros.as_deref() {
                    let lib = dir.join("libmeros");
                    fs::create_dir(&lib)?;
                    extract(repo, "HEAD", &lib)?;
                }
                extract(Path::new(repo), if first { before } else { after }, path)
            }
            None => sample(path, first),
        },
    )
    .and_then(|()| match options.out {
        Some(out) => export(&dir, &out),
        None => Ok(()),
    });
    if fs::remove_dir_all(dir).is_err() {
        eprintln!("warning: replay temporary files may remain");
    }
    result
}

fn export(dir: &Path, out: &Path) -> Result<()> {
    fs::create_dir(out)?;
    for name in [
        "before.csr",
        "after.csr",
        "updated.csr",
        "merged.csr",
        "merged.json",
    ] {
        fs::copy(dir.join(name), out.join(name))?;
    }
    Ok(())
}

fn sample(path: &Path, first: bool) -> Result<()> {
    let version = if first { "0.1.0" } else { "0.2.0" };
    fs::create_dir(path.join("src"))?;
    fs::create_dir(path.join("xtask"))?;
    fs::write(
        path.join("Cargo.toml"),
        format!("[workspace]\n[package]\nname='sample'\nversion='{version}'\nedition='2024'\n"),
    )?;
    fs::write(path.join("src/lib.rs"), "")?;
    let spec = if first { "previous" } else { "current" };
    fs::create_dir(path.join("tests"))?;
    fs::create_dir(path.join("specs"))?;
    fs::write(path.join(format!("specs/{spec}.md")), format!("# {spec}"))?;
    fs::write(path.join("tests/trace.rs"), format!("// specs/{spec}.md"))?;
    fs::write(
        path.join("xtask/tasks.toml"),
        "[tasks.unit]\nargv=['cargo','test','--lib','--test','trace']\n",
    )
}

fn extract(repo: &Path, revision: &str, path: &Path) -> Result<()> {
    let output = Command::new("git")
        .current_dir(repo)
        .args([
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{revision}^{{commit}}"),
        ])
        .stderr(Stdio::inherit())
        .output()?;
    if !output.status.success() {
        return Err(Error::other(format!("cannot resolve {revision}")));
    }
    let commit = String::from_utf8_lossy(&output.stdout);
    println!("{revision} = {}", commit.trim());
    let tar = path.with_extension("tar");
    run(Command::new("git")
        .current_dir(repo)
        .args(["archive", "--format=tar", commit.trim()])
        .stdout(fs::File::create(&tar)?))?;
    run(Command::new("tar").current_dir(path).arg("-xf").arg(tar))
}

// A successful incremental update retains local entity IDs. The path and
// business key following each ID must still agree with a fresh checkout.
fn query_rows<'a>(kind: &str, text: &'a str) -> Result<Vec<&'a str>> {
    text.lines()
        .map(|line| match kind {
            "entities" => {
                let Some((id, row)) = line.split_once('\t') else {
                    return Err(Error::other("missing entity ID"));
                };
                id.parse::<u64>().map_err(Error::other)?;
                Ok(row)
            }
            _ => Ok(line),
        })
        .collect()
}

fn fact_conflict(status: Option<i32>, stdout: &[u8], stderr: &[u8]) -> bool {
    if status != Some(1)
        || !stdout.is_empty()
        || !stderr.ends_with(b"\n")
        || stderr[..stderr.len() - 1].contains(&b'\n')
    {
        return false;
    }
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(stderr) else {
        return false;
    };
    value["code"] == "repo_index.fact_conflict"
        && value["stage"] == "merge"
        && value["operation"] == "merge"
        && value["role"] == "right"
        && value["outcome"] == "failed"
        && value["action"] == "compare_inputs"
        && value.get("warning").is_none()
}

fn check_pair(
    dir: &Path,
    binary: Option<&Path>,
    prepare: impl Fn(&Path, bool) -> Result<()>,
) -> Result<()> {
    // Keep every CLI input and output relative to the disposable directory.
    let manifest = workspace_root().join("Cargo.toml");
    let cli = |args: &[&str]| {
        let mut command = match binary {
            Some(file) => Command::new(file),
            None => {
                let mut cargo = Command::new("cargo");
                cargo
                    .args([
                        "run",
                        "--quiet",
                        "--locked",
                        "--package",
                        PRODUCT,
                        "--manifest-path",
                    ])
                    .arg(&manifest)
                    .arg("--");
                cargo
            }
        };
        command
            .current_dir(dir)
            .arg("--diagnostic-format=json")
            .args(args);
        command
    };
    let index = |args: &[&str]| run(&mut cli(args));
    let update = |repo: &str, state: &str| {
        index(&["update", "--repo", repo, "--state", state])?;
        index(&["check", "--repo", repo, "--state", state])
    };
    for (name, state) in [("before", "before.csr"), ("after", "after.csr")] {
        let path = dir.join(name);
        fs::create_dir(&path)?;
        prepare(&path, name == "before")?;
        update(name, state)?;
    }

    let before = fs::read(dir.join("before.csr"))?;
    let after = fs::read(dir.join("after.csr"))?;
    let conflict = cli(&["merge", "before.csr", "after.csr", "--out", "conflict.csr"]).output()?;
    if !fact_conflict(conflict.status.code(), &conflict.stdout, &conflict.stderr) {
        return Err(Error::other("expected a fact conflict with no stdout"));
    }
    if dir.join("conflict.csr").try_exists()?
        || before != fs::read(dir.join("before.csr"))?
        || after != fs::read(dir.join("after.csr"))?
    {
        return Err(Error::other("failed merge wrote output or modified input"));
    }
    println!("verified repo_index.fact_conflict and unchanged inputs");

    fs::write(dir.join("updated.csr"), &before)?;
    update("after", "updated.csr")?;
    let updated = fs::read(dir.join("updated.csr"))?;
    index(&["update", "--repo", "after", "--state", "updated.csr"])?;
    if updated != fs::read(dir.join("updated.csr"))? {
        return Err(Error::other("unchanged update rewrote the CSR contents"));
    }

    // Merging with a fresh index alone could mask an omitted observation.
    // Rebuild from the incremental result alone before combining the two.
    index(&["export-json", "--state", "after.csr", "--out", "after.json"])?;
    let json = fs::read(dir.join("after.json"))?;
    for (left, right, name) in [
        ("updated.csr", "updated.csr", "canonical"),
        ("updated.csr", "after.csr", "merged"),
        ("after.csr", "updated.csr", "reverse"),
    ] {
        let state = format!("{name}.csr");
        let out = format!("{name}.json");
        index(&["merge", left, right, "--out", &state])?;
        index(&["export-json", "--state", &state, "--out", &out])?;
        if fs::read(dir.join(&state))? != after || fs::read(dir.join(&out))? != json {
            return Err(Error::other(format!(
                "{name} CSR or JSON differs from fresh rebuild"
            )));
        }
    }
    index(&["check", "--repo", "after", "--state", "merged.csr"])?;
    for kind in ["coverage", "checks", "entities"] {
        let query = |state: &str| -> Result<String> {
            let output = cli(&["query", "--state", state, kind])
                .stderr(Stdio::inherit())
                .output()?;
            if !output.status.success() {
                return Err(Error::other(format!(
                    "query process exited with {}",
                    output.status
                )));
            }
            String::from_utf8(output.stdout).map_err(Error::other)
        };
        let fresh = query("after.csr")?;
        let incremental = query("updated.csr")?;
        if query("merged.csr")? != fresh
            || query_rows(kind, &incremental)? != query_rows(kind, &fresh)?
        {
            return Err(Error::other(format!("{kind} differs from fresh rebuild")));
        }
    }
    for (name, bytes) in [
        ("before.csr", before),
        ("after.csr", after),
        ("updated.csr", updated),
    ] {
        if fs::read(dir.join(name))? != bytes {
            return Err(Error::other(format!("replay modified {name}")));
        }
    }
    println!(
        "canonical and merged CSR, JSON, coverage, checks and entity paths match fresh rebuild"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_recognizes_the_reason_independently_of_display() {
        let mut report = serde_json::json!({
            "code":"repo_index.fact_conflict", "operation":"merge", "role":"right",
            "stage":"merge", "action":"compare_inputs", "outcome":"failed",
            "message":"核对版本 \"x\"\nnext",
        });
        let text = format!("{report}\n");
        assert!(fact_conflict(Some(1), b"", text.as_bytes()));
        for code in [Some(0), Some(2), None] {
            assert!(!fact_conflict(code, b"", text.as_bytes()));
        }
        assert!(!fact_conflict(Some(1), b"partial", text.as_bytes()));
        assert!(!fact_conflict(Some(1), b"", format!("{text}\n").as_bytes()));
        assert!(!fact_conflict(Some(1), b"", b"repo_index.fact_conflict\n"));
        for field in [
            "code",
            "stage",
            "role",
            "operation",
            "outcome",
            "action",
            "warning",
        ] {
            let old = report[field].take();
            report[field] = serde_json::json!("different");
            assert!(!fact_conflict(
                Some(1),
                b"",
                format!("{report}\n").as_bytes()
            ));
            report[field] = old;
        }
    }

    #[test]
    fn accepts_independent_options_and_resolves_binary_before_switching_directory() -> Result<()> {
        let options = parse_options(&[])?;
        assert!(options.binary.is_none() && options.out.is_none() && options.libmeros.is_none());
        assert_eq!(
            parse_options(&["--libmeros", "source"])?.libmeros,
            Some(PathBuf::from("source"))
        );
        for args in [
            ["--bin", "Cargo.toml", "--out", "result"],
            ["--out", "result", "--bin", "Cargo.toml"],
        ] {
            let options = parse_options(&args)?;
            assert_eq!(options.binary, Some(env::current_dir()?.join("Cargo.toml")));
            assert_eq!(options.out.as_deref(), Some(Path::new("result")));
        }
        for args in [
            &["--bin"][..],
            &["--libmeros"],
            &["--libmeros", "a", "--libmeros", "b"],
            &["--bin", "."],
            &["--out", "--bin"],
            &["--out", "a", "--out", "b"],
            &["--bin", "Cargo.toml", "--bin", "Cargo.toml"],
            &["--other", "unknown"],
        ] {
            assert!(parse_options(args).is_err(), "{args:?}");
        }
        Ok(())
    }

    #[test]
    fn query_comparison_ignores_only_local_entity_ids() -> Result<()> {
        let fresh = query_rows("entities", "1\tspec\tx\tspecs/x.md\n")?;
        assert_eq!(fresh, query_rows("entities", "20\tspec\tx\tspecs/x.md\n")?);
        assert_ne!(fresh, query_rows("entities", "20\tspec\tx\tspecs/y.md\n")?);
        assert!(query_rows("entities", "bad\tspec\tx").is_err());
        assert!(query_rows("entities", "invalid row\n").is_err());
        assert_eq!(query_rows("checks", "1\tcheck")?, ["1\tcheck"]);
        Ok(())
    }

    #[test]
    fn export_writes_exactly_five_files_and_refuses_existing_directory() -> Result<()> {
        let dir = env::temp_dir().join(format!("meros-repo-index-export-{}", std::process::id()));
        let out = dir.join("result");
        fs::create_dir(&dir)?;
        let names = [
            "before.csr",
            "after.csr",
            "updated.csr",
            "merged.csr",
            "merged.json",
        ];
        for name in names {
            fs::write(dir.join(name), name)?;
        }
        fs::write(dir.join("after.json"), "omit")?;
        export(&dir, &out)?;
        assert_eq!(fs::read_dir(&out)?.count(), names.len());
        for name in names {
            assert_eq!(fs::read(out.join(name))?, name.as_bytes());
        }
        fs::write(out.join("before.csr"), "preserved")?;
        assert_eq!(
            export(&dir, &out).unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(out.join("before.csr"))?, b"preserved");
        fs::remove_dir_all(dir)
    }
}
