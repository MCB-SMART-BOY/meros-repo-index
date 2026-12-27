//! External repository observation: `cargo metadata`, `git ls-files`, TOML,
//! JSON and real source/spec text reads.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

use meros::Provenance;
use serde_json::Value;

use crate::error::{AppResult, Reason};
use crate::model::{CHECKED_BY, CONTAINS, DEPENDS_ON, EntityKey, Expected, VALIDATES};

#[derive(Clone, Debug)]
struct RawTarget {
    name: String,
    kind: String,
    path: String,
}

#[derive(Clone, Debug)]
struct RawPackage {
    name: String,
    version: String,
    manifest_path: String,
    dir: String,
    dependencies: BTreeSet<String>,
    targets: Vec<RawTarget>,
}

fn relative_path(repo: &Path, path: &Path) -> AppResult<String> {
    let candidate = if path.is_absolute() {
        path.to_path_buf()
    } else {
        repo.join(path)
    };
    let canonical = candidate.canonicalize()?;
    let relative = canonical
        .strip_prefix(repo)
        .map_err(|e| Reason::OutsideRepository.caused_by(e))?;
    Ok(relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/"))
}

fn parent_rel(path: &str) -> String {
    path.rsplit_once('/')
        .map(|(parent, _)| parent.to_owned())
        .unwrap_or_default()
}

fn load_metadata(repo: &Path) -> AppResult<Vec<RawPackage>> {
    let output = Command::new("cargo")
        .current_dir(repo)
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .output()
        .map_err(|e| Reason::Metadata.caused_by(e))?;
    if !output.status.success() {
        return Err(Reason::Cargo(output.status).into());
    }
    let root: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| Reason::Metadata.caused_by(error))?;
    let mut members: BTreeSet<&str> = root["workspace_members"]
        .as_array()
        .ok_or(Reason::Metadata)?
        .iter()
        .map(Value::as_str)
        .collect::<Option<_>>()
        .ok_or(Reason::Metadata)?;
    let packages = root["packages"].as_array().ok_or(Reason::Metadata)?;
    let mut result = Vec::new();
    for package in packages {
        let id = package["id"].as_str().ok_or(Reason::Metadata)?;
        if !members.remove(id) {
            continue;
        }
        let name = package["name"].as_str().ok_or(Reason::Metadata)?.to_owned();
        let version = package["version"]
            .as_str()
            .ok_or(Reason::Metadata)?
            .to_owned();
        let manifest = package["manifest_path"].as_str().ok_or(Reason::Metadata)?;
        let manifest_path = relative_path(repo, Path::new(manifest))?;
        let mut dependencies = BTreeSet::new();
        for entry in package["dependencies"].as_array().ok_or(Reason::Metadata)? {
            let dep_name = entry["name"].as_str().ok_or(Reason::Metadata)?;
            dependencies.insert(dep_name.to_owned());
        }
        let mut targets = Vec::new();
        for target in package["targets"].as_array().ok_or(Reason::Metadata)? {
            let target_name = target["name"].as_str().ok_or(Reason::Metadata)?.to_owned();
            let kinds: Vec<&str> = target["kind"]
                .as_array()
                .ok_or(Reason::Metadata)?
                .iter()
                .map(Value::as_str)
                .collect::<Option<_>>()
                .filter(|v: &Vec<_>| !v.is_empty())
                .ok_or(Reason::Metadata)?;
            let src = target["src_path"].as_str().ok_or(Reason::Metadata)?;
            let path = relative_path(repo, Path::new(src))?;
            targets.push(RawTarget {
                name: target_name,
                kind: format!("target.{}", kinds.join("+")),
                path,
            });
        }
        targets.sort_by(|a, b| a.name.cmp(&b.name));
        result.push(RawPackage {
            dir: parent_rel(&manifest_path),
            name,
            version,
            manifest_path,
            dependencies,
            targets,
        });
    }
    if !members.is_empty() {
        return Err(Reason::Metadata.into());
    }
    result.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(result)
}

fn list_files(repo: &Path) -> AppResult<Vec<String>> {
    let git = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .output();
    let mut files = Vec::new();
    if let Ok(output) = &git
        && output.status.success()
    {
        for part in output
            .stdout
            .split(|byte| *byte == 0)
            .filter(|p| !p.is_empty())
        {
            let path = std::str::from_utf8(part).map_err(|e| Reason::GitPath.caused_by(e))?;
            if path.starts_with(".meros/") {
                continue;
            }
            // --cached can still name deleted files or directories replaced
            // by files. Do not turn an unrelated I/O error into a deletion.
            match fs::metadata(repo.join(path)) {
                Ok(meta) if meta.is_file() => files.push(path.to_owned()),
                Ok(_) => {}
                Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {}
                Err(e) => return Err(e.into()),
            }
        }
    } else if repo.join(".git").try_exists()? {
        // A broken Git index must not silently change the file selection
        // policy to include ignored files from a recursive walk.
        let output = git?;
        return Err(Reason::Git(output.status).into());
    } else {
        walk_files(repo, repo, &mut files)?;
    }
    files.sort();
    files.dedup();
    Ok(files)
}

fn walk_files(repo: &Path, dir: &Path, out: &mut Vec<String>) -> AppResult<()> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<_, _>>()?;
    entries.sort();
    for path in entries {
        let file_type = fs::symlink_metadata(&path)?.file_type();
        if file_type.is_dir() {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            if name == ".git" || name == "target" || name == ".meros" {
                continue;
            }
            walk_files(repo, &path, out)?;
        } else if file_type.is_file() {
            let relative = path
                .strip_prefix(repo)
                .map_err(|e| Reason::OutsideRepository.caused_by(e))?;
            out.push(
                relative
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/"),
            );
        }
    }
    Ok(())
}

fn is_token_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '-'
}

fn contains_bounded(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    haystack.match_indices(needle).any(|(index, _)| {
        let before = haystack[..index].chars().next_back();
        let after = haystack[index + needle.len()..].chars().next();
        !before.is_some_and(is_token_char) && !after.is_some_and(is_token_char)
    })
}

fn references_spec(content: &str, spec_name: &str) -> bool {
    contains_bounded(content, &format!("specs/{spec_name}")) || contains_bounded(content, spec_name)
}

#[derive(Default)]
struct Selection<'a> {
    packages: BTreeSet<&'a str>,
    tests: BTreeSet<&'a str>,
    examples: BTreeSet<&'a str>,
    lib: bool,
}

impl<'a> Selection<'a> {
    fn parse(command: &[&'a str]) -> Self {
        let mut selected = Self::default();
        let mut args = command.iter().copied().take_while(|&arg| arg != "--");
        while let Some(arg) = args.next() {
            if arg == "--lib" {
                selected.lib = true;
                continue;
            }
            let (option, value) = match arg.split_once('=') {
                Some((option, value)) => (option, Some(value)),
                None if arg.starts_with("-p") && arg.len() > 2 => ("-p", Some(&arg[2..])),
                None => (arg, None),
            };
            let names = match option {
                "--test" => &mut selected.tests,
                "--example" => &mut selected.examples,
                "-p" | "--package" => &mut selected.packages,
                _ => continue,
            };
            if let Some(name) = value.or_else(|| args.next()) {
                names.insert(name);
            }
        }
        selected
    }

    fn includes(&self, target: &RawTarget) -> bool {
        match target.kind.as_str() {
            "target.lib" => self.lib,
            "target.example" => self.examples.contains(target.name.as_str()),
            "target.test" => self.tests.contains(target.name.as_str()),
            _ => false,
        }
    }
}

pub fn scan_repo(repo: &Path) -> AppResult<Expected> {
    let repo = repo.canonicalize()?;
    if !fs::metadata(&repo)?.is_dir() || !fs::metadata(repo.join("Cargo.toml"))?.is_file() {
        return Err(Reason::Repository.into());
    }
    let packages = load_metadata(&repo)?;
    let files = list_files(&repo)?;
    let mut expected = Expected::default();

    let mut package_keys: BTreeMap<String, EntityKey> = BTreeMap::new();
    let mut test_sources: Vec<(EntityKey, String)> = Vec::new();
    for package in &packages {
        let pkg_key = expected.add_entity("package", &package.name, &package.manifest_path)?;
        expected.add_fact(
            &format!("package:{}", package.name),
            "version",
            &package.version,
        )?;
        package_keys.insert(package.name.clone(), pkg_key.clone());
        for target in &package.targets {
            let target_key = expected.add_entity(&target.kind, &target.name, &target.path)?;
            expected.add_relation(CONTAINS, &pkg_key, &target_key, Provenance::Observed)?;
            if target.kind == "target.test" {
                test_sources.push((target_key, target.path.clone()));
            }
        }
    }

    for package in &packages {
        let Some(dependent) = package_keys.get(&package.name) else {
            continue;
        };
        for dependency in &package.dependencies {
            if dependency == &package.name {
                continue;
            }
            let Some(dependency_key) = package_keys.get(dependency) else {
                continue;
            };
            expected.add_relation(DEPENDS_ON, dependent, dependency_key, Provenance::Observed)?;
        }
    }

    let mut module_prefixes: Vec<(String, EntityKey)> = packages
        .iter()
        .filter_map(|package| {
            let key = package_keys.get(&package.name)?;
            let prefix = if package.dir.is_empty() {
                "src/".to_owned()
            } else {
                format!("{}/src/", package.dir)
            };
            Some((prefix, key.clone()))
        })
        .collect();
    module_prefixes.sort_by_key(|entry| std::cmp::Reverse(entry.0.len()));
    for file in &files {
        if file.ends_with(".rs")
            && let Some((_, package_key)) = module_prefixes
                .iter()
                .find(|(prefix, _)| file.starts_with(prefix))
        {
            let module_key = expected.add_entity("module", file, file)?;
            expected.add_relation(CONTAINS, package_key, &module_key, Provenance::Observed)?;
        }
        if file.starts_with(".agents/") {
            expected.add_entity("agent_file", file, file)?;
        }
    }

    let mut spec_keys: BTreeMap<String, EntityKey> = BTreeMap::new();
    for file in &files {
        let Some(rest) = file.strip_prefix("specs/") else {
            continue;
        };
        if rest.contains('/') || !rest.ends_with(".md") {
            continue;
        }
        let stem = rest.trim_end_matches(".md");
        let content =
            fs::read_to_string(repo.join(file)).map_err(|error| Reason::Spec.caused_by(error))?;
        let title = content
            .lines()
            .find_map(|line| {
                let trimmed = line.trim_start();
                trimmed
                    .strip_prefix("# ")
                    .map(str::trim)
                    .filter(|title| !title.is_empty())
            })
            .unwrap_or(stem)
            .to_owned();
        let spec_key = expected.add_entity("spec", stem, file)?;
        expected.add_fact(&format!("spec:{stem}"), "title", &title)?;
        spec_keys.insert(stem.to_owned(), spec_key);
    }

    for (test_key, test_path) in &test_sources {
        let content = fs::read_to_string(repo.join(test_path))
            .map_err(|error| Reason::TestSource.caused_by(error))?;
        for (spec_name, spec_key) in &spec_keys {
            if references_spec(&content, spec_name) {
                expected.add_relation(VALIDATES, test_key, spec_key, Provenance::Observed)?;
            }
        }
    }

    let registry_rel = "xtask/tasks.toml";
    let registry_path = repo.join(registry_rel);
    let registry_text = fs::read_to_string(&registry_path)
        .map_err(|error| Reason::TaskRegistry.caused_by(error))?;
    let registry: toml::Value =
        toml::from_str(&registry_text).map_err(|error| Reason::TaskRegistry.caused_by(error))?;
    let checks = registry
        .get("tasks")
        .and_then(|value| value.as_table())
        .ok_or(Reason::TaskRegistry)?;
    let mut checks = checks.iter().collect::<Vec<_>>();
    checks.sort_by_key(|(name, _)| *name);
    for (name, entry) in checks {
        let array = entry
            .get("argv")
            .and_then(|value| value.as_array())
            .ok_or(Reason::TaskArguments)?;
        let command: Vec<_> = array
            .iter()
            .map(toml::Value::as_str)
            .collect::<Option<_>>()
            .ok_or(Reason::TaskArguments)?;
        if command
            .first()
            .is_none_or(|program| program.trim().is_empty())
        {
            return Err(Reason::TaskArguments.into());
        }
        let check_key = expected.add_entity("check", name, registry_rel)?;
        let selected = Selection::parse(&command);
        for package in &packages {
            if !selected.packages.is_empty() && !selected.packages.contains(package.name.as_str()) {
                continue;
            }
            for target in package.targets.iter().filter(|t| selected.includes(t)) {
                let target_key = (target.kind.clone(), target.name.clone());
                expected.add_relation(CHECKED_BY, &check_key, &target_key, Provenance::Observed)?;
            }
        }
    }

    Ok(expected)
}
