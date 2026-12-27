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
    let drift = fixture.diagnostic(&["check", "--repo", "repo", "--state", "index.csr"]);
    assert_eq!(drift["outcome"], "different");
    assert_eq!(drift["count"], 2);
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
        let report = fixture.diagnostic(&["export-json", "--state", "index.csr", "--out", path]);
        assert_eq!(report["code"], "repo_index.output_alias");
        assert_eq!(report["role"], "out");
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

impl Fixture {
    fn diagnostic(&self, args: &[&str]) -> serde_json::Value {
        let output = self
            .command(env!("CARGO_BIN_EXE_meros-repo-index"))
            .current_dir(&self.0)
            .arg("--diagnostic-format=json")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        let text = std::str::from_utf8(&output.stderr).unwrap();
        assert_eq!(text.lines().count(), 1);
        assert!(text.ends_with('\n'));
        assert!(!text.contains("PRIVATE"), "{text:?}");
        serde_json::from_str(text).expect("expected one JSON diagnostic")
    }
}

#[test]
fn truncated_inputs_retain_the_operation_and_role() {
    let fixture = Fixture::tracked("roles");
    let original = fixture.read("index.csr");
    let cut = "PRIVATE-cut.csr";
    fs::write(fixture.0.join(cut), b"x").unwrap();
    for (args, role) in [
        (&["query", "--state", cut, "summary"][..], "state"),
        (&["check", "--state", cut, "--repo", "repo"], "state"),
        (&["merge", cut, "index.csr", "--out", "out"], "left"),
        (&["merge", "index.csr", cut, "--out", "out"], "right"),
        (&["export-json", "--state", cut, "--out", "out"], "state"),
    ] {
        let mut expected = serde_json::json!({
            "operation": args[0], "role": role, "outcome": "failed",
            "code":"repo_index.state_truncated", "stage":"recover", "action":"restore_or_rebuild"
        });
        if args[0] == "query" {
            expected["query"] = serde_json::json!("summary");
        }
        assert_eq!(fixture.diagnostic(args), expected);
        assert!(!fixture.0.join("out").exists());
        assert_eq!(fixture.read(cut), b"x");
        assert_eq!(fixture.read("index.csr"), original);
    }
    let missing = fixture.diagnostic(&["merge", "index.csr", "PRIVATE", "--out", "out"]);
    assert_eq!(missing["code"], "repo_index.state_missing");
    assert_eq!(missing["role"], "right");
    assert_eq!(missing["stage"], "read");
}

#[test]
fn a_title_change_is_drift_for_check_and_a_fact_conflict_for_merge() {
    let fixture = Fixture::tracked("conflict");
    let old = fixture.read("index.csr");
    fs::write(
        fixture.0.join("repo/specs/obsolete.md"),
        "# PRIVATE \"new\" title\n",
    )
    .unwrap();
    let args = ["check", "--repo", "repo", "--state", "index.csr"];
    assert_eq!(
        fixture.diagnostic(&args),
        serde_json::json!({
            "operation":"check", "role":"state", "outcome":"different", "count":1,
            "code":"repo_index.drift", "stage":"compare", "action":"review_changes"
        })
    );
    let drift = fixture.cli(&args, 1);
    assert!(!drift.contains("PRIVATE"));
    assert!(!drift.contains("obsolete"));
    fixture.update("other.csr");
    let new = fixture.read("other.csr");
    for (left, right) in [("index.csr", "other.csr"), ("other.csr", "index.csr")] {
        assert_eq!(
            fixture.diagnostic(&["merge", left, right, "--out", "out"]),
            serde_json::json!({
                "operation":"merge", "role":"right", "outcome":"failed",
                "code":"repo_index.fact_conflict", "stage":"merge", "action":"compare_inputs"
            })
        );
        assert!(!fixture.0.join("out").exists());
        assert_eq!(fixture.read("index.csr"), old);
        assert_eq!(fixture.read("other.csr"), new);
    }
}

#[test]
fn invalid_or_private_arguments_do_not_leak_into_diagnostics() {
    let fixture = Fixture::new("args");
    for args in [
        &["PRIVATE\"\ncmd"][..],
        &["query", "--PRIVATE\n"],
        &["merge", "--out"],
    ] {
        let failure = fixture.diagnostic(args);
        assert_eq!(failure["code"], "repo_index.usage");
        assert_eq!(failure["stage"], "arguments");
        assert_eq!(failure["action"], "check_arguments");
    }
}

#[test]
fn diagnostics_do_not_mix_with_successful_queries() {
    let fixture = Fixture::tracked("stdout");
    let args = ["query", "--state", "index.csr", "summary"];
    let expected = fixture.cli(&args, 0);
    let output = fixture
        .command(env!("CARGO_BIN_EXE_meros-repo-index"))
        .current_dir(&fixture.0)
        .arg("--diagnostic-format=json")
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    assert_eq!(output.stdout, expected.as_bytes());
}

#[test]
fn recovery_differentiates_versions_identity_and_damage_from_read_failures() {
    let fixture = Fixture::tracked("codes");
    let original = fixture.read("index.csr");
    assert_eq!(&original[..8], b"MEROSCSR");
    let mut version = original.clone();
    version[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    let mut identity = original.clone();
    let id = b"meros-repo-index-v1";
    let offset = identity.windows(id.len()).position(|v| v == id).unwrap();
    identity[offset..offset + 7].copy_from_slice(b"PRIVATE");
    for (bytes, code, action) in [
        (version, "repo_index.state_version", "check_version"),
        (identity, "repo_index.state_identity", "check_input"),
        (
            b"PRIVATE-data".to_vec(),
            "repo_index.state_invalid",
            "restore_or_rebuild",
        ),
    ] {
        fs::write(fixture.0.join("bad"), &bytes).unwrap();
        let report = fixture.diagnostic(&["query", "--state", "bad", "summary"]);
        assert_eq!(report["code"], code);
        assert_eq!(report["stage"], "recover");
        assert_eq!(report["action"], action);
        assert_eq!(fixture.read("bad"), bytes);
    }
    let failure = fixture.diagnostic(&["query", "--state", "repo", "summary"]);
    assert_eq!(failure["code"], "repo_index.state_read");
    assert_eq!(failure["stage"], "read");
}

#[test]
fn private_inputs_are_absent_from_human_and_machine_errors() {
    let fixture = Fixture::tracked("private");
    let before = fixture.read("index.csr");
    fs::write(fixture.0.join("repo/xtask/tasks.toml"), "[tasks.PRIVATE\n").unwrap();
    for (args, code) in [
        (
            &["update", "--state", "index.csr", "--repo", "repo"][..],
            "repo_index.task_registry",
        ),
        (
            &[
                "query",
                "--state",
                "index.csr",
                "relations",
                "PRIVATE\"\nvalue",
            ],
            "repo_index.unknown_schema",
        ),
        (
            &["query", "--state", "PRIVATE", "coverage"],
            "repo_index.state_missing",
        ),
        (&["PRIVATE\ncommand"], "repo_index.usage"),
        (
            &["merge", "index.csr", "index.csr", "--out", "index.csr"],
            "repo_index.output_exists",
        ),
    ] {
        let report = fixture.diagnostic(args);
        assert_eq!(report["code"], code);
        let output = fixture
            .command(env!("CARGO_BIN_EXE_meros-repo-index"))
            .current_dir(&fixture.0)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        let message = std::str::from_utf8(&output.stderr).unwrap();
        assert_eq!(message.lines().count(), 1);
        assert!(!message.contains("PRIVATE"));
        assert_eq!(fixture.read("index.csr"), before);
    }
}

#[cfg(unix)]
#[test]
fn non_utf8_arguments_report_usage_without_panicking() {
    use std::os::unix::ffi::OsStrExt;
    let fixture = Fixture::new("utf8");
    let output = fixture
        .command(env!("CARGO_BIN_EXE_meros-repo-index"))
        .current_dir(&fixture.0)
        .args(["--diagnostic-format=json", "query", "--state"])
        .arg(std::ffi::OsStr::from_bytes(b"PRIVATE\xff"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let report: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(report["code"], "repo_index.usage");
}

#[test]
fn query_validates_usage_before_opening_a_snapshot() {
    let fixture = Fixture::new("arguments-first");
    fs::write(fixture.0.join("broken"), b"bad").unwrap();
    for (state, code) in [
        ("broken", "repo_index.state_truncated"),
        ("missing", "repo_index.state_missing"),
    ] {
        let run = |suffix: &[&str]| {
            let mut args = vec!["query", "--state", state];
            args.extend_from_slice(suffix);
            fixture.diagnostic(&args)
        };
        for invalid in [
            &[][..],
            &["PRIVATE"],
            &["summary", "extra"],
            &["checks", "extra"],
            &["coverage", "extra"],
            &["relations"],
            &["relations", ""],
            &["relations", "a", "b"],
            &["entities", "a", "b"],
            &["entities", ""],
        ] {
            let error = run(invalid);
            assert_eq!(error["code"], "repo_index.usage", "{state} {invalid:?}");
            assert_eq!(error["stage"], "arguments");
            assert_eq!(error["action"], "check_arguments");
        }
        for valid in [
            &["summary"][..],
            &["entities", "PRIVATE"],
            &["relations", "PRIVATE"],
        ] {
            assert_eq!(run(valid)["code"], code);
        }
    }
    assert_eq!(fixture.read("broken"), b"bad");
    assert!(!fixture.0.join("missing").exists());
}

#[test]
fn help_and_version_work_without_a_workspace_or_snapshot() {
    let fixture = Fixture::new("discovery");
    let run = |args: &[&str]| {
        let output = fixture
            .command(env!("CARGO_BIN_EXE_meros-repo-index"))
            .current_dir(&fixture.0)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success() && output.stderr.is_empty());
        String::from_utf8(output.stdout).unwrap()
    };
    let help = run(&["--help"]);
    assert_eq!(help, run(&["--diagnostic-format=json", "-h"]));
    for option in ["--state", "--repo", "--out", "--diagnostic-format=json"] {
        assert!(help.contains(option));
    }
    let version = format!("meros-repo-index {}\n", env!("CARGO_PKG_VERSION"));
    assert_eq!(run(&["--version"]), version);
    assert_eq!(run(&["-V"]), version);
    assert_eq!(
        fixture.diagnostic(&["--help", "PRIVATE"])["code"],
        "repo_index.usage"
    );
    assert!(fixture.0.read_dir().unwrap().next().is_none());
}
