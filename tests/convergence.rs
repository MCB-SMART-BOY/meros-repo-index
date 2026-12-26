//! End-to-end checks against an actual Git index and its unstaged working tree.
use std::fs;
use std::path::PathBuf;
use std::process::Command;

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Fixture {
    fn new(name: &str) -> Self {
        let temp = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
        fs::create_dir_all(&temp).unwrap();
        let root = temp.join(format!("index-{name}-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }

    // A caller running tests from a hook may have exported a real Git index.
    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        for (key, _) in std::env::vars_os() {
            if key.as_encoded_bytes().starts_with(b"GIT_") {
                command.env_remove(key);
            }
        }
        command.env("GIT_CONFIG_GLOBAL", self.0.join("gitconfig"));
        command
    }

    fn tracked(name: &str) -> Self {
        let fixture = Self::new(name);
        let repo = fixture.0.join("repo");
        fs::create_dir(&repo).unwrap();
        for dir in ["src", "src/retired", "tests", "specs", "xtask"] {
            fs::create_dir(repo.join(dir)).unwrap();
        }
        for (file, text) in [
            (
                "Cargo.toml",
                "[workspace]\n[package]\nname='sample'\nversion='1.0.0'\nedition='2024'\n",
            ),
            ("src/lib.rs", ""),
            ("src/obsolete.rs", ""),
            ("src/retired/child.rs", ""),
            ("specs/obsolete.md", "# Old\n"),
            ("tests/trace.rs", "// specs/obsolete.md\n"),
            (
                "xtask/tasks.toml",
                "[tasks.verify]\nargv=['cargo','test','--test','trace']\n",
            ),
        ] {
            fs::write(repo.join(file), text).unwrap();
        }
        for args in [&["init", "-q"][..], &["add", "-f", "."]] {
            let status = fixture
                .command("git")
                .current_dir(&repo)
                .args(args)
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?}");
        }
        fixture.update("index.csr");
        fixture
    }

    fn cli(&self, args: &[&str], code: i32) -> String {
        let output = self
            .command(env!("CARGO_BIN_EXE_meros-repo-index"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(code), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    fn update(&self, state: &str) -> String {
        self.cli(&["update", "--repo", "repo", "--state", state], 0)
    }

    fn read(&self, file: &str) -> Vec<u8> {
        fs::read(self.0.join(file)).unwrap()
    }
}

#[test]
fn first_update_persists_even_an_empty_workspace() {
    let fixture = Fixture::new("empty");
    let repo = fixture.0.join("repo");
    fs::create_dir_all(repo.join("xtask")).unwrap();
    fs::write(repo.join("Cargo.toml"), "[workspace]\n").unwrap();
    fs::write(repo.join("xtask/tasks.toml"), "[tasks]\n").unwrap();
    assert!(fixture.update("empty.csr").contains("changed=false"));
    let check = fixture.cli(&["check", "--repo", "repo", "--state", "empty.csr"], 0);
    assert!(check.contains("entities=0 facts=0 relations=0"));
}

#[test]
fn unstaged_changes_converge_with_a_fresh_scan() {
    let fixture = Fixture::tracked("unstaged");
    let repo = fixture.0.join("repo");
    fs::remove_file(repo.join("src/obsolete.rs")).unwrap();
    let drift = fixture.cli(&["check", "--repo", "repo", "--state", "index.csr"], 1);
    assert!(drift.contains("unexpected entity module:src/obsolete.rs"));
    // A cached file can now be a directory, or its parent can be a file.
    fs::create_dir(repo.join("src/obsolete.rs")).unwrap();
    fs::remove_dir_all(repo.join("src/retired")).unwrap();
    fs::write(repo.join("src/retired"), "").unwrap();
    fs::remove_file(repo.join("specs/obsolete.md")).unwrap();
    fs::write(repo.join("specs/current.md"), "# Current\n").unwrap();
    fs::write(repo.join("tests/trace.rs"), "// specs/current.md\n").unwrap();

    fixture.update("index.csr");
    fixture.update("fresh.csr");
    fixture.cli(
        &["merge", "index.csr", "fresh.csr", "--out", "merged.csr"],
        0,
    );
    for state in ["index.csr", "fresh.csr", "merged.csr"] {
        fixture.cli(&["check", "--repo", "repo", "--state", state], 0);
        assert_eq!(
            fixture.cli(&["query", "--state", state, "coverage"], 0),
            "spec current — Current\n  test trace\n    checks: verify\n"
        );
        assert!(
            fixture
                .cli(&["query", "--state", state, "checks"], 0)
                .contains("verify -> target.test:trace")
        );
        let entities = fixture.cli(&["query", "--state", state, "entities"], 0);
        assert!(entities.contains("\tspec\tcurrent\tspecs/current.md\n"));
        assert!(!entities.contains("obsolete"));
        assert!(!entities.contains("retired"));
        fixture.cli(
            &[
                "export-json",
                "--state",
                state,
                "--out",
                &format!("{state}.json"),
            ],
            0,
        );
    }
    // Incremental updates retain local IDs. The merge canonically rebuilds them.
    for suffix in ["csr", "csr.json"] {
        assert_eq!(
            fixture.read(&format!("merged.{suffix}")),
            fixture.read(&format!("fresh.{suffix}"))
        );
    }
}

#[test]
fn failed_updates_preserve_existing_bytes() {
    let fixture = Fixture::tracked("failures");
    let before = fixture.read("index.csr");
    let registry = fixture.0.join("repo/xtask/tasks.toml");
    let valid = fs::read(&registry).unwrap();
    fs::write(&registry, "[tasks.broken").unwrap();
    let update = ["update", "--repo", "repo", "--state", "index.csr"];
    fixture.cli(&update, 1);
    assert_eq!(fixture.read("index.csr"), before);

    fs::write(&registry, valid).unwrap();
    let truncated = &before[..before.len() / 2];
    fs::write(fixture.0.join("index.csr"), truncated).unwrap();
    for state in ["index.csr", "not-yet/../index.csr"] {
        fixture.cli(&["update", "--repo", "repo", "--state", state], 1);
        assert_eq!(fixture.read("index.csr"), truncated, "{state}");
    }

    // A broken Git index must not silently opt ignored files into the scan.
    fs::write(fixture.0.join("index.csr"), &before).unwrap();
    fs::write(fixture.0.join("repo/.gitignore"), "src/ignored.rs\n").unwrap();
    fs::write(fixture.0.join("repo/src/ignored.rs"), "").unwrap();
    fixture.cli(&["check", "--repo", "repo", "--state", "index.csr"], 0);
    fs::write(fixture.0.join("repo/.git/index"), b"broken").unwrap();
    fixture.cli(&update, 1);
    assert_eq!(fixture.read("index.csr"), before);
}

#[test]
fn json_export_never_replaces_the_input_snapshot() {
    let fixture = Fixture::tracked("alias");
    let before = fixture.read("index.csr");
    #[cfg(unix)]
    {
        fs::hard_link(fixture.0.join("index.csr"), fixture.0.join("linked.csr")).unwrap();
        std::os::unix::fs::symlink(".", fixture.0.join("alias")).unwrap();
    }
    for path in [
        "index.csr",
        "repo/../index.csr",
        "nonexistent/../index.csr",
        #[cfg(unix)]
        "linked.csr",
        #[cfg(unix)]
        "alias/index.csr",
    ] {
        fixture.cli(&["export-json", "--state", "index.csr", "--out", path], 1);
        assert_eq!(fixture.read("index.csr"), before, "{path}");
    }
}

#[cfg(unix)]
#[test]
fn unchanged_update_preserves_the_file() {
    use std::os::unix::fs::MetadataExt;

    let fixture = Fixture::tracked("unchanged");
    let inode = || fs::metadata(fixture.0.join("index.csr")).unwrap().ino();
    let before = inode();
    assert!(fixture.update("index.csr").contains("changed=false"));
    assert_eq!(inode(), before);
}
