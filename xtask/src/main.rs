use std::env;
use std::fs;
use std::io::{Error, Result};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const HELP: &str = "cargo xtask <task>
  quick          check formatting, Clippy, tests and smoke
  ci             run quick and package the crate
  release-check  require a clean Git tree, run quick and dry-run publication
  smoke          check the CLI on a disposable pair of sample workspaces
  replay --repo <path> --before <ref> --after <ref> [--bin <file>] [--out <new-dir>]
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
        ["quick"] => quick(),
        ["ci"] => {
            quick()?;
            run(Command::new("cargo").args(["package", "--locked"]))
        }
        ["release-check"] => {
            let status = Command::new("git")
                .args(["status", "--porcelain", "--untracked-files=normal"])
                .output()?;
            if !status.status.success() || !status.stdout.is_empty() {
                return Err(Error::other("release-check requires a clean Git tree"));
            }
            quick()?;
            run(Command::new("cargo").args(["publish", "--dry-run", "--locked"]))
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
    let status = cmd
        .status()
        .map_err(|error| Error::other(format!("{cmd:?}: {error}")))?;
    if !status.success() {
        return Err(Error::other(format!("{cmd:?} failed ({status})")));
    }
    Ok(())
}

fn quick() -> Result<()> {
    for dir in [".", "xtask"] {
        let cargo = |args: &[&str]| run(Command::new("cargo").current_dir(dir).args(args));
        cargo(&["fmt", "--check"])?;
        cargo(&[
            "clippy",
            "--locked",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ])?;
        cargo(&["test", "--locked"])?;
    }
    replay(None, &[])
}

#[derive(Default)]
struct Options {
    binary: Option<PathBuf>,
    out: Option<PathBuf>,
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
                    return Err(Error::other(format!("--bin is not a file: {value}")));
                }
                options.binary = Some(file);
            }
            "--out" if options.out.is_none() => options.out = Some(PathBuf::from(value)),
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
            Some((repo, before, after)) => extract(repo, if first { before } else { after }, path),
            None => sample(path, first),
        },
    )
    .and_then(|()| match options.out {
        Some(out) => export(&dir, &out),
        None => Ok(()),
    });
    result.and(fs::remove_dir_all(dir))
}

fn export(dir: &Path, out: &Path) -> Result<()> {
    fs::create_dir(out)
        .map_err(|error| Error::new(error.kind(), format!("--out {}: {error}", out.display())))?;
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
    fs::write(
        path.join("xtask/tasks.toml"),
        "[tasks.unit]\nargv=['cargo','test','--lib']\n",
    )
}

fn extract(repo: &str, revision: &str, path: &Path) -> Result<()> {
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

fn check_pair(
    dir: &Path,
    binary: Option<&Path>,
    prepare: impl Fn(&Path, bool) -> Result<()>,
) -> Result<()> {
    // Keep every CLI input and output relative to the disposable directory.
    let manifest = env::current_dir()?.join("Cargo.toml");
    let cli = |args: &[&str]| {
        let mut command = match binary {
            Some(file) => Command::new(file),
            None => {
                let mut cargo = Command::new("cargo");
                cargo
                    .args(["run", "--quiet", "--locked", "--manifest-path"])
                    .arg(&manifest)
                    .arg("--");
                cargo
            }
        };
        command.current_dir(dir).args(args);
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
    let message = String::from_utf8_lossy(&conflict.stderr);
    if conflict.status.code() != Some(1) || !message.contains("conflicting fact payload for ") {
        return Err(Error::other(format!(
            "expected a conflicting fact, got {}. {message}",
            conflict.status
        )));
    }
    if dir.join("conflict.csr").try_exists()?
        || before != fs::read(dir.join("before.csr"))?
        || after != fs::read(dir.join("after.csr"))?
    {
        return Err(Error::other("failed merge wrote output or modified input"));
    }
    println!("expected conflict: {}", message.trim());

    fs::write(dir.join("updated.csr"), before)?;
    update("after", "updated.csr")?;
    index(&["merge", "updated.csr", "after.csr", "--out", "merged.csr"])?;
    index(&["check", "--repo", "after", "--state", "merged.csr"])?;
    for (state, json) in [("after.csr", "after.json"), ("merged.csr", "merged.json")] {
        index(&["export-json", "--state", state, "--out", json])?;
    }
    if fs::read(dir.join("merged.csr"))? != after
        || fs::read(dir.join("merged.json"))? != fs::read(dir.join("after.json"))?
    {
        return Err(Error::other("merged index differs from fresh rebuild"));
    }
    println!("merged CSR and JSON match fresh rebuild");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_independent_options_and_resolves_binary_before_switching_directory() -> Result<()> {
        let options = parse_options(&[])?;
        assert!(options.binary.is_none() && options.out.is_none());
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
