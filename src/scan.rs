//! External repository observation: `cargo metadata`, `git ls-files`, TOML,
//! JSON and real source/spec text reads.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use meros_core::Provenance;
use serde_json::Value;

use crate::model::{
    AppResult, CHECKED_BY, CONTAINS, DEPENDS_ON, EntityKey, Expected, VALIDATES, io_error,
};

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

#[derive(Default)]
struct TargetIndex {
    tests: BTreeMap<String, EntityKey>,
    examples: BTreeMap<String, EntityKey>,
    libs_by_package: BTreeMap<String, EntityKey>,
    all_libs: Vec<EntityKey>,
}

fn relative_path(repo: &Path, path: &Path) -> AppResult<String> {
    let candidate = if path.is_absolute() {
        path.to_path_buf()
    } else {
        repo.join(path)
    };
    let canonical = candidate.canonicalize().map_err(|error| {
        io_error(format!(
            "cannot resolve path '{}': {error}",
            candidate.display()
        ))
    })?;
    let relative = canonical.strip_prefix(repo).map_err(|_| {
        io_error(format!(
            "path '{}' lies outside repository '{}'",
            canonical.display(),
            repo.display()
        ))
    })?;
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
        .map_err(|error| io_error(format!("failed to spawn cargo metadata: {error}")))?;
    if !output.status.success() {
        return Err(io_error(format!(
            "cargo metadata failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let root: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| io_error(format!("invalid cargo metadata JSON: {error}")))?;
    let members: BTreeSet<&str> = root["workspace_members"]
        .as_array()
        .ok_or_else(|| io_error("cargo metadata has no workspace_members array"))?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let packages = root["packages"]
        .as_array()
        .ok_or_else(|| io_error("cargo metadata has no packages array"))?;
    let mut result = Vec::new();
    for package in packages {
        let id = package["id"]
            .as_str()
            .ok_or_else(|| io_error("cargo package has no id"))?;
        if !members.contains(id) {
            continue;
        }
        let name = package["name"]
            .as_str()
            .ok_or_else(|| io_error("cargo package has no name"))?
            .to_owned();
        let version = package["version"]
            .as_str()
            .ok_or_else(|| io_error(format!("package '{name}' has no version")))?
            .to_owned();
        let manifest = package["manifest_path"]
            .as_str()
            .ok_or_else(|| io_error(format!("package '{name}' has no manifest_path")))?;
        let manifest_path = relative_path(repo, Path::new(manifest))?;
        let mut dependencies = BTreeSet::new();
        if let Some(entries) = package["dependencies"].as_array() {
            for entry in entries {
                if let Some(dep_name) = entry["name"].as_str() {
                    dependencies.insert(dep_name.to_owned());
                }
            }
        }
        let mut targets = Vec::new();
        let target_entries = package["targets"]
            .as_array()
            .ok_or_else(|| io_error(format!("package '{name}' has no targets")))?;
        for target in target_entries {
            let target_name = target["name"]
                .as_str()
                .ok_or_else(|| io_error(format!("package '{name}' target has no name")))?
                .to_owned();
            let kinds: Vec<&str> = target["kind"]
                .as_array()
                .ok_or_else(|| io_error(format!("target '{target_name}' has no kind")))?
                .iter()
                .filter_map(Value::as_str)
                .collect();
            if kinds.is_empty() {
                return Err(io_error(format!("target '{target_name}' has empty kind")));
            }
            let src = target["src_path"]
                .as_str()
                .ok_or_else(|| io_error(format!("target '{target_name}' has no src_path")))?;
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
    result.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(result)
}

fn list_files(repo: &Path) -> AppResult<Vec<String>> {
    if let Ok(output) = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .output()
        && output.status.success()
    {
        let mut files = Vec::new();
        for part in output
            .stdout
            .split(|byte| *byte == 0)
            .filter(|p| !p.is_empty())
        {
            let path = std::str::from_utf8(part)
                .map_err(|_| io_error("git ls-files returned a non-UTF-8 path"))?;
            files.push(path.to_owned());
        }
        files.sort();
        files.dedup();
        files.retain(|file| !file.starts_with(".meros/"));
        return Ok(files);
    }
    let mut files = Vec::new();
    walk_files(repo, repo, &mut files)?;
    files.sort();
    files.dedup();
    files.retain(|file| !file.starts_with(".meros/"));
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
            let relative = path.strip_prefix(repo).map_err(|_| {
                io_error(format!("path '{}' escaped repository root", path.display()))
            })?;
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

fn parse_command_targets(
    command: &[String],
) -> (BTreeSet<String>, BTreeSet<String>, bool, Option<String>) {
    let mut tests = BTreeSet::new();
    let mut examples = BTreeSet::new();
    let mut lib = false;
    let mut package = None;
    let mut index = 0;
    while index < command.len() {
        let arg = command[index].as_str();
        match arg {
            "--test" => {
                if let Some(value) = command.get(index + 1) {
                    tests.insert(value.clone());
                    index += 1;
                }
            }
            "--example" => {
                if let Some(value) = command.get(index + 1) {
                    examples.insert(value.clone());
                    index += 1;
                }
            }
            "--lib" => lib = true,
            "-p" | "--package" => {
                if let Some(value) = command.get(index + 1) {
                    package = Some(value.clone());
                    index += 1;
                }
            }
            _ => {
                if let Some(value) = arg.strip_prefix("--test=") {
                    tests.insert(value.to_owned());
                } else if let Some(value) = arg.strip_prefix("--example=") {
                    examples.insert(value.to_owned());
                } else if let Some(value) = arg.strip_prefix("--package=") {
                    package = Some(value.to_owned());
                } else if let Some(value) = arg.strip_prefix("-p")
                    && !value.is_empty()
                {
                    package = Some(value.to_owned());
                }
            }
        }
        index += 1;
    }
    (tests, examples, lib, package)
}

pub fn scan_repo(repo: &Path) -> AppResult<Expected> {
    if !repo.is_dir() {
        return Err(io_error(format!(
            "repository path '{}' is not a directory",
            repo.display()
        )));
    }
    let repo = repo.canonicalize()?;
    let packages = load_metadata(&repo)?;
    let files = list_files(&repo)?;
    let mut expected = Expected::default();
    let workspace_names: BTreeSet<String> = packages.iter().map(|pkg| pkg.name.clone()).collect();

    let mut package_keys: BTreeMap<String, EntityKey> = BTreeMap::new();
    let mut target_index = TargetIndex::default();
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
            expected.add_relation(
                CONTAINS,
                &[
                    ("container", pkg_key.clone()),
                    ("contained", target_key.clone()),
                ],
                Provenance::Observed,
            )?;
            match target.kind.as_str() {
                "target.test" => {
                    target_index
                        .tests
                        .insert(target.name.clone(), target_key.clone());
                    test_sources.push((target_key, target.path.clone()));
                }
                "target.example" => {
                    target_index
                        .examples
                        .insert(target.name.clone(), target_key.clone());
                }
                "target.lib" => {
                    target_index
                        .libs_by_package
                        .insert(package.name.clone(), target_key.clone());
                    target_index.all_libs.push(target_key);
                }
                _ => {}
            }
        }
    }

    for package in &packages {
        let Some(dependent) = package_keys.get(&package.name) else {
            continue;
        };
        for dependency in &package.dependencies {
            if dependency == &package.name || !workspace_names.contains(dependency) {
                continue;
            }
            let Some(dependency_key) = package_keys.get(dependency) else {
                continue;
            };
            expected.add_relation(
                DEPENDS_ON,
                &[
                    ("dependent", dependent.clone()),
                    ("dependency", dependency_key.clone()),
                ],
                Provenance::Observed,
            )?;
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
            expected.add_relation(
                CONTAINS,
                &[
                    ("container", package_key.clone()),
                    ("contained", module_key),
                ],
                Provenance::Observed,
            )?;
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
        let content = fs::read_to_string(repo.join(file))
            .map_err(|error| io_error(format!("cannot read spec '{file}': {error}")))?;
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
            .map_err(|error| io_error(format!("cannot read test source '{test_path}': {error}")))?;
        for (spec_name, spec_key) in &spec_keys {
            if references_spec(&content, spec_name) {
                expected.add_relation(
                    VALIDATES,
                    &[("test", test_key.clone()), ("spec", spec_key.clone())],
                    Provenance::Observed,
                )?;
            }
        }
    }

    let registry_rel = "xtask/tasks.toml";
    let registry_path = repo.join(registry_rel);
    let registry_text = fs::read_to_string(&registry_path).map_err(|error| {
        io_error(format!(
            "cannot read task registry '{}': {error}",
            registry_path.display()
        ))
    })?;
    let registry: toml::Value = toml::from_str(&registry_text)
        .map_err(|error| io_error(format!("invalid TOML in '{registry_rel}': {error}")))?;
    let checks = registry
        .get("tasks")
        .and_then(|value| value.as_table())
        .ok_or_else(|| io_error(format!("'{registry_rel}' has no [tasks] table")))?;
    let mut check_names: Vec<&String> = checks.keys().collect();
    check_names.sort();
    for name in check_names {
        let entry = checks
            .get(name)
            .ok_or_else(|| io_error("missing check entry"))?;
        let array = entry
            .get("argv")
            .and_then(|value| value.as_array())
            .ok_or_else(|| io_error(format!("check '{name}' has no argv array")))?;
        let mut command = Vec::new();
        for item in array {
            let arg = item.as_str().ok_or_else(|| {
                io_error(format!("check '{name}' argv contains a non-string item"))
            })?;
            command.push(arg.to_owned());
        }
        let check_key = expected.add_entity("check", name, registry_rel)?;
        let (tests, examples, lib, package) = parse_command_targets(&command);
        for target_name in tests {
            if let Some(target_key) = target_index.tests.get(&target_name) {
                expected.add_relation(
                    CHECKED_BY,
                    &[("check", check_key.clone()), ("target", target_key.clone())],
                    Provenance::Observed,
                )?;
            }
        }
        for target_name in examples {
            if let Some(target_key) = target_index.examples.get(&target_name) {
                expected.add_relation(
                    CHECKED_BY,
                    &[("check", check_key.clone()), ("target", target_key.clone())],
                    Provenance::Observed,
                )?;
            }
        }
        if lib {
            if let Some(package_name) = package {
                if let Some(target_key) = target_index.libs_by_package.get(&package_name) {
                    expected.add_relation(
                        CHECKED_BY,
                        &[("check", check_key.clone()), ("target", target_key.clone())],
                        Provenance::Observed,
                    )?;
                }
            } else {
                for target_key in &target_index.all_libs {
                    expected.add_relation(
                        CHECKED_BY,
                        &[("check", check_key.clone()), ("target", target_key.clone())],
                        Provenance::Observed,
                    )?;
                }
            }
        }
    }

    Ok(expected)
}
