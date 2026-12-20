use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use meros::{BoundStore, DeriveExt, Provenance};

use crate::model::{
    ENTITY, ExpectedRelation, RelKey, STORE_ID, apply_expected, build_registry, ensure_schema,
    expected_derived_keys, load_state, save_state, store_id,
};
use crate::query::{
    check_drift, derived_count, export_json, query_checks, query_coverage, query_entities,
    query_relations, query_summary, state_counts,
};
use crate::scan::scan_repo;

// Verify the identifiers in the external format independently of the role descriptors.
const CONTAINS: &str = "index.contains";
const VALIDATES: &str = "index.validates";
const CHECKED_BY: &str = "index.checked_by";
const DEPENDS_ON: &str = "index.depends_on";

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

struct TempDir {
    path: PathBuf,
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn temp_dir(name: &str) -> TempDir {
    let serial = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "meros-repo-index-test-{}-{serial}-{name}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    TempDir { path }
}

fn write_file(path: &std::path::Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

fn key(kind: &str, name: &str) -> (String, String) {
    (kind.to_owned(), name.to_owned())
}

fn relation_key(schema: &str, bindings: &[(&str, &(String, String))]) -> RelKey {
    let bindings: Vec<(String, (String, String))> = bindings
        .iter()
        .map(|(role, key)| ((*role).to_owned(), (*key).clone()))
        .collect();
    RelKey::new(schema, &bindings)
}

fn make_fixture(name: &str) -> TempDir {
    let dir = temp_dir(name);
    let root = &dir.path;
    write_file(
        &root.join("Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/a\", \"crates/b\", \"crates/c\"]\n",
    );
    write_file(
        &root.join("crates/a/Cargo.toml"),
        "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\nb = { path = \"../b\" }\n",
    );
    write_file(&root.join("crates/a/src/lib.rs"), "pub fn a() {}\n");
    write_file(
        &root.join("crates/a/tests/spec_a.rs"),
        "// specs/alpha.md and a bare beta reference\n#[test]\nfn ok() {}\n",
    );
    write_file(&root.join("crates/a/examples/ex_a.rs"), "fn main() {}\n");
    write_file(
        &root.join("crates/b/Cargo.toml"),
        "[package]\nname = \"b\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\nc = { path = \"../c\" }\n",
    );
    write_file(&root.join("crates/b/src/lib.rs"), "pub fn b() {}\n");
    write_file(
        &root.join("crates/c/Cargo.toml"),
        "[package]\nname = \"c\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[lib]\nname = \"c_lib\"\n",
    );
    write_file(&root.join("crates/c/src/lib.rs"), "pub fn c() {}\n");
    write_file(
        &root.join("specs/alpha.md"),
        "# Alpha Spec\n\nBody references specs/alpha.md.\n",
    );
    write_file(&root.join("specs/beta.md"), "# Beta Spec\n\nBody.\n");
    write_file(&root.join(".agents/context/note.md"), "# Note\n");
    write_file(
        &root.join("xtask/tasks.toml"),
        "version = 1\n\n[tasks.test-a]\ndescription = \"test\"\nargv = [\"cargo\", \"test\", \"-p\", \"a\", \"--test\", \"spec_a\"]\neffect = \"read-only\"\n\n\
         [tasks.lib-c]\ndescription = \"lib\"\nargv = [\"cargo\", \"test\", \"-p\", \"c\", \"--lib\"]\neffect = \"read-only\"\n\n\
         [tasks.example-a]\ndescription = \"example\"\nargv = [\"cargo\", \"run\", \"-p\", \"a\", \"--example\", \"ex_a\"]\neffect = \"read-only\"\n\n\
         [tasks.noop]\ndescription = \"noop\"\nargv = [\"cargo\", \"fmt\", \"--all\", \"--\", \"--check\"]\neffect = \"read-only\"\n",
    );
    dir
}

fn fresh_store_with_state(
    repo: &std::path::Path,
) -> (BoundStore, meros::CodecRegistry, crate::model::Expected) {
    let registry = build_registry().unwrap();
    let mut store = BoundStore::new(store_id().unwrap());
    ensure_schema(&mut store).unwrap();
    let expected = scan_repo(repo).unwrap();
    let stats = apply_expected(&mut store, &expected).unwrap();
    assert!(stats.changed());
    (store, registry, expected)
}

#[test]
fn scan_extracts_metadata_registry_specs_and_targets() {
    let dir = make_fixture("scan");
    let expected = scan_repo(&dir.path).unwrap();
    for kind in ["package", "target.lib", "target.test", "target.example"] {
        assert!(
            expected.entities.keys().any(|(k, _)| k == kind),
            "missing kind {kind}"
        );
    }
    assert!(expected.entities.contains_key(&key("package", "a")));
    assert!(expected.entities.contains_key(&key("package", "b")));
    assert!(expected.entities.contains_key(&key("package", "c")));
    assert!(
        expected
            .entities
            .contains_key(&key("target.test", "spec_a"))
    );
    assert!(
        expected
            .entities
            .contains_key(&key("target.example", "ex_a"))
    );
    assert!(expected.entities.contains_key(&key("target.lib", "c_lib")));
    assert!(expected.entities.contains_key(&key("spec", "alpha")));
    assert!(expected.entities.contains_key(&key("spec", "beta")));
    assert!(expected.entities.contains_key(&key("check", "test-a")));
    assert!(
        expected
            .entities
            .contains_key(&key("agent_file", ".agents/context/note.md"))
    );
    assert!(
        expected
            .entities
            .contains_key(&key("module", "crates/a/src/lib.rs"))
    );
    assert_eq!(
        expected
            .facts
            .get(&("spec:alpha".to_owned(), "title".to_owned()))
            .unwrap()
            .value,
        "Alpha Spec"
    );
    assert_eq!(
        expected
            .facts
            .get(&("package:c".to_owned(), "version".to_owned()))
            .unwrap()
            .value,
        "0.1.0"
    );

    let test_key = key("target.test", "spec_a");
    assert!(expected.direct.contains_key(&relation_key(
        VALIDATES,
        &[("test", &test_key), ("spec", &key("spec", "alpha"))],
    )));
    assert!(expected.direct.contains_key(&relation_key(
        VALIDATES,
        &[("test", &test_key), ("spec", &key("spec", "beta"))],
    )));
    assert!(expected.direct.contains_key(&relation_key(
        CHECKED_BY,
        &[("check", &key("check", "test-a")), ("target", &test_key),],
    )));
    assert!(expected.direct.contains_key(&relation_key(
        CHECKED_BY,
        &[
            ("check", &key("check", "lib-c")),
            ("target", &key("target.lib", "c_lib")),
        ],
    )));
    assert!(expected.direct.contains_key(&relation_key(
        CHECKED_BY,
        &[
            ("check", &key("check", "example-a")),
            ("target", &key("target.example", "ex_a")),
        ],
    )));
    assert!(!expected.direct.contains_key(&relation_key(
        CHECKED_BY,
        &[("check", &key("check", "noop")), ("target", &test_key),],
    )));
    assert!(expected.direct.contains_key(&relation_key(
        DEPENDS_ON,
        &[
            ("dependent", &key("package", "a")),
            ("dependency", &key("package", "b")),
        ],
    )));
    assert!(expected.direct.contains_key(&relation_key(
        DEPENDS_ON,
        &[
            ("dependent", &key("package", "b")),
            ("dependency", &key("package", "c")),
        ],
    )));
    assert!(expected.direct.contains_key(&relation_key(
        CONTAINS,
        &[
            ("container", &key("package", "a")),
            ("contained", &key("module", "crates/a/src/lib.rs")),
        ],
    )));
    let derived = expected_derived_keys(&expected);
    assert_eq!(derived.len(), 1);
    assert!(derived.contains(&relation_key(
        DEPENDS_ON,
        &[
            ("dependent", &key("package", "a")),
            ("dependency", &key("package", "c")),
        ],
    )));
}

#[test]
fn update_is_idempotent_check_passes_and_derivation_is_annotated_only() {
    let dir = make_fixture("idempotent");
    let state_dir = temp_dir("idempotent-state");
    let state_path = state_dir.path.join("repo-index.csr");
    let (store, registry, expected) = fresh_store_with_state(&dir.path);
    let revision = store.revision().as_u64();
    save_state(&state_path, &store, &registry).unwrap();

    let (mut recovered, _) = load_state(&state_path).unwrap();
    assert_eq!(recovered.store_id().as_bytes(), STORE_ID.as_bytes());
    assert_eq!(recovered.revision().as_u64(), revision);
    let stats = apply_expected(&mut recovered, &expected).unwrap();
    assert!(!stats.changed());
    assert_eq!(
        recovered.revision().as_u64(),
        revision,
        "idempotent update must not bump revision"
    );
    assert!(check_drift(&recovered, &expected).unwrap().is_empty());

    let derived = derived_count(&recovered).unwrap();
    assert_eq!(derived, 1, "a->c is the single transitive product");
    for schema in [CONTAINS, VALIDATES, CHECKED_BY] {
        for relation in recovered.relations_of(schema).unwrap() {
            assert_ne!(recovered.provenance_of(relation), Some(Provenance::Derived));
        }
    }
    let transitive = recovered
        .relations_of(DEPENDS_ON)
        .unwrap()
        .filter(|id| recovered.provenance_of(*id) == Some(Provenance::Derived))
        .count();
    assert_eq!(transitive, derived);
    assert_eq!(recovered.derive().unwrap(), 0);
    assert_eq!(store.revision().as_u64(), revision);
}

#[test]
fn check_detects_drift_after_real_fixture_changes() {
    let dir = make_fixture("drift");
    let (store, _registry, expected) = fresh_store_with_state(&dir.path);
    assert!(check_drift(&store, &expected).unwrap().is_empty());

    write_file(
        &dir.path.join("crates/a/tests/spec_a.rs"),
        "// no spec references here now\n#[test]\nfn ok() {}\n",
    );
    write_file(&dir.path.join("specs/gamma.md"), "# Gamma Spec\n");
    let changed = scan_repo(&dir.path).unwrap();
    let drift = check_drift(&store, &changed).unwrap();
    assert!(!drift.is_empty());
    assert!(drift.iter().any(|line| line.contains("spec:gamma")));
    assert!(drift.iter().any(|line| line.contains("relation")));
}

#[test]
fn failed_update_transaction_rolls_back_state() {
    let dir = make_fixture("rollback");
    let (mut store, registry, _expected) = fresh_store_with_state(&dir.path);
    let before_revision = store.revision().as_u64();
    let before_bytes = store.export(&registry).unwrap();
    let before_entities = store.objects_of_type(ENTITY).count();

    let mut bad = scan_repo(&dir.path).unwrap();
    bad.entities
        .remove(&key("agent_file", ".agents/context/note.md"));
    bad.entities.get_mut(&key("package", "a")).unwrap().path =
        "crates/a/Cargo.toml.updated".to_owned();
    let bogus_bindings = vec![
        ("bogus".to_owned(), key("target.test", "spec_a")),
        ("spec".to_owned(), key("spec", "alpha")),
    ];
    let bogus_key = RelKey::new(VALIDATES, &bogus_bindings);
    bad.direct.insert(
        bogus_key,
        ExpectedRelation {
            provenance: Provenance::Observed,
            bindings: bogus_bindings,
        },
    );
    let error = apply_expected(&mut store, &bad).unwrap_err();
    assert!(
        error.to_string().contains("does not declare role"),
        "{error}"
    );
    assert_eq!(store.revision().as_u64(), before_revision);
    assert_eq!(store.objects_of_type(ENTITY).count(), before_entities);
    assert_eq!(store.export(&registry).unwrap(), before_bytes);
}

#[test]
fn csr_recovery_queries_and_json_export_are_consistent() {
    let dir = make_fixture("roundtrip");
    let state_dir = temp_dir("roundtrip-state");
    let state_path = state_dir.path.join("repo-index.csr");
    let (store, registry, expected) = fresh_store_with_state(&dir.path);
    save_state(&state_path, &store, &registry).unwrap();
    let bytes = fs::read(&state_path).unwrap();
    let (recovered, _) = load_state(&state_path).unwrap();
    assert!(check_drift(&recovered, &expected).unwrap().is_empty());
    assert_eq!(store.export(&registry).unwrap(), bytes);

    let summary = query_summary(&recovered).unwrap();
    assert!(summary.contains("store_id: meros-repo-index-v1"));
    assert!(summary.contains("revision:"));
    assert!(summary.contains("index.depends_on"));

    let coverage = query_coverage(&recovered).unwrap();
    assert!(coverage.contains("spec alpha — Alpha Spec"));
    assert!(coverage.contains("test spec_a"));
    assert!(coverage.contains("checks: test-a"));

    let checks = query_checks(&recovered).unwrap();
    assert!(checks.contains("test-a -> target.test:spec_a"));
    assert!(checks.contains("lib-c -> target.lib:c_lib"));
    assert!(checks.contains("example-a -> target.example:ex_a"));
    assert!(checks.contains("checks without targets:"));
    assert!(checks.contains("  noop"));

    let entities = query_entities(&recovered, Some("target.test")).unwrap();
    assert!(entities.contains("spec_a"));
    assert!(!entities.contains("package\t"));

    let relations = query_relations(&recovered, DEPENDS_ON).unwrap();
    assert!(relations.contains("provenance=observed"));
    assert!(relations.contains("provenance=derived"));
    assert!(relations.contains("lineage=transitive(dependent->dependency)"));
    assert!(relations.contains("dependent=package:a dependency=package:c"));

    let json_a = export_json(&store).unwrap();
    let json_b = export_json(&recovered).unwrap();
    assert_eq!(json_a, json_b);
    assert_eq!(json_a["store_id"], STORE_ID);
    assert_eq!(json_a["revision"], store.revision().as_u64());
    let relations_json = json_a["relations"].as_array().unwrap();
    assert!(relations_json.iter().any(|relation| {
        relation["schema"] == DEPENDS_ON
            && relation["provenance"] == "derived"
            && relation["lineage"]["rule"] == "transitive"
    }));
    assert!(relations_json.iter().any(|relation| {
        relation["schema"] == VALIDATES && relation["roles"]["spec"][0] == "spec:alpha"
    }));
    let reparsed: serde_json::Value =
        serde_json::from_str(&serde_json::to_string(&json_a).unwrap()).unwrap();
    assert_eq!(reparsed, json_a);
    let counts = state_counts(&recovered).unwrap();
    assert_eq!(counts.entities, expected.entities.len());
    assert_eq!(counts.facts, expected.facts.len());
    assert!(counts.relations > expected.direct.len());
}

#[test]
fn updating_a_spec_link_preserves_other_ids_and_resolves_both_query_directions() {
    let dir = make_fixture("link-update");
    let (mut store, registry, _) = fresh_store_with_state(&dir.path);
    let unchanged = store.relations_of(CHECKED_BY).unwrap().collect::<Vec<_>>();
    let before = store.revision().as_u64();

    write_file(&dir.path.join("specs/gamma.md"), "# Gamma Spec\n");
    write_file(
        &dir.path.join("crates/a/tests/spec_a.rs"),
        "// specs/gamma.md\n#[test]\nfn ok() {}\n",
    );
    let expected = scan_repo(&dir.path).unwrap();
    let stats = apply_expected(&mut store, &expected).unwrap();
    assert_eq!((stats.inserted_relations, stats.removed_relations), (1, 2));
    let bytes = store.export(&registry).unwrap();
    let recovered = BoundStore::recover(&bytes, &store_id().unwrap(), &registry).unwrap();
    assert_eq!(recovered.revision().as_u64(), before + 1);
    assert!(recovered.relations_of(CHECKED_BY).unwrap().eq(unchanged));
    assert!(check_drift(&recovered, &expected).unwrap().is_empty());
    assert_eq!(
        query_coverage(&recovered).unwrap(),
        concat!(
            "spec alpha — Alpha Spec\n  (no validating tests)\n",
            "spec beta — Beta Spec\n  (no validating tests)\n",
            "spec gamma — Gamma Spec\n  test spec_a\n    checks: test-a\n",
        )
    );
    assert!(
        query_checks(&recovered)
            .unwrap()
            .contains("test-a -> target.test:spec_a")
    );
}

#[test]
fn removing_and_restoring_a_dependency_rebuilds_transitive_results() {
    let dir = make_fixture("dependency-update");
    let (mut store, _, original) = fresh_store_with_state(&dir.path);
    let before = store.revision().as_u64();
    write_file(
        &dir.path.join("crates/b/Cargo.toml"),
        "[package]\nname = \"b\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    let reduced = scan_repo(&dir.path).unwrap();
    apply_expected(&mut store, &reduced).unwrap();
    assert_eq!(derived_count(&store).unwrap(), 0);
    assert!(check_drift(&store, &reduced).unwrap().is_empty());
    let stats = apply_expected(&mut store, &original).unwrap();
    assert_eq!(stats.derived_relations, 1);
    assert!(check_drift(&store, &original).unwrap().is_empty());
    assert_eq!(store.revision().as_u64(), before + 2);
}
