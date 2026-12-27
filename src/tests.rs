use std::error::Error;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use meros::{BoundStore, DeriveExt, Links, ObjectId, Objects, Provenance, Store};

use crate::error::{Reason, Role};
use crate::model::{
    ENTITY, FACT, IndexEntity, IndexFact, RelKey, STORE_ID, apply_expected, expected_derived_keys,
    index_model, load_state, merge_states, new_state, save_state, store_id,
};
use crate::query::{
    Drift, Record, check_drift, derived_count, export_json, query_checks, query_coverage,
    query_entities, query_relations, query_summary, state_counts,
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
    fs::create_dir(&path).unwrap();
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

fn id_of<T: Eq + Send + Sync + 'static>(store: &Store, objects: Objects<T>, value: &T) -> ObjectId {
    objects
        .iter(store)
        .map(Result::unwrap)
        .find(|(_, row)| *row == value)
        .unwrap()
        .0
}

fn relation_key(schema: &'static str, bindings: &[(&'static str, &(String, String)); 2]) -> RelKey {
    let [(from, source), (to, target)] = *bindings;
    RelKey::new(Links::new(schema, from, to), source.clone(), target.clone())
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

fn fresh_store_with_state(repo: &std::path::Path) -> (BoundStore, crate::model::Expected) {
    let mut store = new_state().unwrap();
    let expected = scan_repo(repo).unwrap();
    let stats = apply_expected(&mut store, &expected).unwrap();
    assert!(stats.changed());
    (store, expected)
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
    let (store, expected) = fresh_store_with_state(&dir.path);
    let revision = store.revision().as_u64();
    save_state(&state_path, &store).unwrap();

    let mut recovered = load_state(&state_path).unwrap();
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
    let (store, expected) = fresh_store_with_state(&dir.path);
    assert!(check_drift(&store, &expected).unwrap().is_empty());

    write_file(
        &dir.path.join("crates/a/tests/spec_a.rs"),
        "// no spec references here now\n#[test]\nfn ok() {}\n",
    );
    write_file(&dir.path.join("specs/gamma.md"), "# Gamma Spec\n");
    let changed = scan_repo(&dir.path).unwrap();
    let drift = check_drift(&store, &changed).unwrap();
    assert!(!drift.is_empty());
    assert!(drift.contains(&Drift::Missing(Record::Entity(key("spec", "gamma")))));
    assert!(
        drift
            .iter()
            .any(|d| matches!(d, Drift::Unexpected(Record::Relation(r)) if r.schema == VALIDATES))
    );
}

#[test]
fn failed_update_transaction_rolls_back_state() {
    let dir = make_fixture("rollback");
    let (mut store, _expected) = fresh_store_with_state(&dir.path);
    let before_revision = store.revision().as_u64();
    let before_bytes = index_model().export(&store).unwrap();
    let before_entities = store.objects_of_type(ENTITY.key()).count();

    let mut bad = scan_repo(&dir.path).unwrap();
    bad.entities
        .remove(&key("agent_file", ".agents/context/note.md"));
    bad.entities.get_mut(&key("package", "a")).unwrap().path =
        "crates/a/Cargo.toml.updated".to_owned();
    bad.add_relation(
        Links::new(VALIDATES, "bogus", "spec"),
        &key("target.test", "spec_a"),
        &key("spec", "alpha"),
        Provenance::Observed,
    )
    .unwrap();
    let error = apply_expected(&mut store, &bad).unwrap_err();
    assert!(
        matches!(error.source().unwrap().downcast_ref::<meros::MerosError>(),
        Some(meros::MerosError::UnknownRole {schema, role}) if schema == VALIDATES && role == "bogus")
    );
    assert_eq!(store.revision().as_u64(), before_revision);
    assert_eq!(store.objects_of_type(ENTITY.key()).count(), before_entities);
    assert_eq!(index_model().export(&store).unwrap(), before_bytes);
}

#[test]
fn csr_recovery_queries_and_json_export_are_consistent() {
    let dir = make_fixture("roundtrip");
    let state_dir = temp_dir("roundtrip-state");
    let state_path = state_dir.path.join("repo-index.csr");
    let (store, expected) = fresh_store_with_state(&dir.path);
    save_state(&state_path, &store).unwrap();
    let bytes = fs::read(&state_path).unwrap();
    let recovered = load_state(&state_path).unwrap();
    assert!(check_drift(&recovered, &expected).unwrap().is_empty());
    assert_eq!(index_model().export(&store).unwrap(), bytes);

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
    let (mut store, _) = fresh_store_with_state(&dir.path);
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
    let bytes = index_model().export(&store).unwrap();
    let recovered = index_model().recover(&bytes, &store_id().unwrap()).unwrap();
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
    let (mut store, original) = fresh_store_with_state(&dir.path);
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

#[test]
fn repairing_duplicate_keys_keeps_the_first_ids_and_retargets_links() {
    let dir = make_fixture("duplicate");
    let (mut store, expected) = fresh_store_with_state(&dir.path);
    let alpha = &expected.entities[&key("spec", "alpha")];
    let title = &expected.facts[&key("spec:alpha", "title")];
    let first = id_of(&store, ENTITY, alpha);
    let first_fact = id_of(&store, FACT, title);
    let (relation, test) = crate::model::VALIDATES
        .sources(&store, first)
        .unwrap()
        .next()
        .unwrap();
    store.remove(relation.object_id()).unwrap();
    let duplicate = store.insert(alpha.clone(), Provenance::Observed).unwrap();
    let duplicate_fact = store.insert(title.clone(), Provenance::Observed).unwrap();
    crate::model::VALIDATES
        .insert(&mut store, test, duplicate, Provenance::Observed)
        .unwrap();

    let bytes = index_model().export(&store).unwrap();
    let mut recovered = index_model().recover(&bytes, &store_id().unwrap()).unwrap();
    let drift = check_drift(&recovered, &expected).unwrap();
    assert_eq!(
        drift,
        [
            Drift::Duplicate(Record::Entity(key("spec", "alpha")), 2),
            Drift::Duplicate(Record::Fact(key("spec:alpha", "title")), 2)
        ]
    );
    let stats = apply_expected(&mut recovered, &expected).unwrap();
    assert_eq!((stats.removed_entities, stats.removed_facts), (1, 1));
    assert_eq!((stats.removed_relations, stats.inserted_relations), (1, 1));
    assert_eq!(recovered.get::<IndexFact>(first_fact).unwrap(), title);
    assert!(!recovered.exists(duplicate_fact));
    assert!(!recovered.exists(duplicate));
    assert!(
        crate::model::VALIDATES
            .sources(&recovered, first)
            .unwrap()
            .map(|(_, object)| object)
            .eq([test])
    );
    assert!(check_drift(&recovered, &expected).unwrap().is_empty());
    assert!(!apply_expected(&mut recovered, &expected).unwrap().changed());
}

#[test]
fn incompatible_role_names_in_recovered_links_are_errors() {
    let mut store = BoundStore::new(store_id().unwrap());
    ENTITY.register(&mut store).unwrap();
    FACT.register(&mut store).unwrap();
    for links in [
        crate::model::CONTAINS,
        Links::new(VALIDATES, "test", "wrong"),
        crate::model::CHECKED_BY,
        crate::model::DEPENDS_ON,
    ] {
        links
            .register(&mut store, ENTITY.key(), ENTITY.key())
            .unwrap();
    }
    let dir = make_fixture("wrong-role");
    let expected = scan_repo(&dir.path).unwrap();
    let test = store
        .insert(
            expected.entities[&key("target.test", "spec_a")].clone(),
            Provenance::Observed,
        )
        .unwrap();
    let spec = store
        .insert(
            expected.entities[&key("spec", "alpha")].clone(),
            Provenance::Observed,
        )
        .unwrap();
    store
        .insert_relation(
            VALIDATES,
            &[("test", test), ("wrong", spec)],
            Provenance::Observed,
        )
        .unwrap();
    assert!(index_model().export(&store).is_err());
    let registry = index_model().registry();
    let bytes = store.export(registry).unwrap();
    let path = dir.path.join("wrong-role.csr");
    fs::write(&path, &bytes).unwrap();
    assert!(crate::update_index(&dir.path, &path).is_err());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    let mut recovered = BoundStore::recover(&bytes, &store_id().unwrap(), registry).unwrap();
    let error = query_relations(&recovered, VALIDATES).unwrap_err();
    assert!(
        matches!(error.source().unwrap().downcast_ref::<meros::ModelError>(),
        Some(meros::ModelError::Store(meros::MerosError::UnknownRole {schema, role})) if schema == VALIDATES && role == "spec")
    );
    assert!(query_summary(&recovered).is_err());
    assert!(query_coverage(&recovered).is_err());
    assert!(export_json(&recovered).is_err());
    assert!(check_drift(&recovered, &expected).is_err());
    assert!(apply_expected(&mut recovered, &expected).is_err());
    assert_eq!(recovered.export(registry).unwrap(), bytes);
}

#[test]
fn recovered_parallel_links_preserve_order_until_update_keeps_the_first() {
    let dir = make_fixture("parallel");
    let (mut store, expected) = fresh_store_with_state(&dir.path);
    let alpha = id_of(&store, ENTITY, &expected.entities[&key("spec", "alpha")]);
    let (original, test) = crate::model::VALIDATES
        .sources(&store, alpha)
        .unwrap()
        .next()
        .unwrap();
    store.remove(original.object_id()).unwrap();
    let first = store
        .insert_relation(
            VALIDATES,
            &[("spec", alpha), ("test", test)],
            Provenance::Observed,
        )
        .unwrap();
    let second = crate::model::VALIDATES
        .insert(&mut store, test, alpha, Provenance::Observed)
        .unwrap();

    let bytes = index_model().export(&store).unwrap();
    let mut recovered = index_model().recover(&bytes, &store_id().unwrap()).unwrap();
    let json = export_json(&recovered).unwrap();
    for (id, first_role) in [(first, "spec"), (second, "test")] {
        let link = json["relations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id.object_id().as_raw())
            .unwrap();
        assert_eq!(link["bindings"][0]["role"], first_role);
    }
    assert!(
        query_coverage(&recovered)
            .unwrap()
            .contains("spec alpha — Alpha Spec\n  test spec_a")
    );
    let drift = check_drift(&recovered, &expected).unwrap();
    assert_eq!(drift.len(), 1);
    assert!(matches!(&drift[0], Drift::Duplicate(Record::Relation(r),2) if r.schema == VALIDATES));
    let stats = apply_expected(&mut recovered, &expected).unwrap();
    assert_eq!((stats.removed_relations, stats.inserted_relations), (1, 0));
    assert!(recovered.exists(first.object_id()));
    assert!(!recovered.exists(second.object_id()));
    assert!(check_drift(&recovered, &expected).unwrap().is_empty());
}

#[test]
fn missing_endpoint_reports_the_business_key_and_rolls_back_writes() {
    let dir = make_fixture("missing-endpoint");
    let (mut store, mut expected) = fresh_store_with_state(&dir.path);
    let before = index_model().export(&store).unwrap();
    expected.entities.remove(&key("spec", "alpha"));
    expected
        .facts
        .get_mut(&key("spec:beta", "title"))
        .unwrap()
        .value = "changed".into();
    let error = apply_expected(&mut store, &expected).unwrap_err();
    assert_eq!(
        error.reason,
        Reason::MissingEntity {
            schema: VALIDATES,
            key: key("spec", "alpha")
        }
    );
    assert_eq!(index_model().export(&store).unwrap(), before);
}

#[test]
fn payload_edits_preserve_entity_fact_and_relation_ids() {
    let dir = make_fixture("payload-update");
    let (mut store, mut expected) = fresh_store_with_state(&dir.path);
    let entity = expected.entities.get_mut(&key("spec", "alpha")).unwrap();
    let fact = expected.facts.get_mut(&key("spec:alpha", "title")).unwrap();
    let entity_id = id_of(&store, ENTITY, entity);
    let fact_id = id_of(&store, FACT, fact);
    let relations = store.relations_of(VALIDATES).unwrap().collect::<Vec<_>>();
    let revision = store.revision().as_u64();
    entity.path = "other/alpha.md".into();
    fact.value = "Revised title".into();
    let stats = apply_expected(&mut store, &expected).unwrap();
    assert_eq!((stats.updated_entities, stats.updated_facts), (1, 1));
    let bytes = index_model().export(&store).unwrap();
    let mut recovered = index_model().recover(&bytes, &store_id().unwrap()).unwrap();
    assert_eq!(recovered.revision().as_u64(), revision + 1);
    assert_eq!(
        recovered.get::<IndexEntity>(entity_id).unwrap(),
        &expected.entities[&key("spec", "alpha")]
    );
    assert_eq!(
        recovered.get::<IndexFact>(fact_id).unwrap(),
        &expected.facts[&key("spec:alpha", "title")]
    );
    assert!(recovered.relations_of(VALIDATES).unwrap().eq(relations));
    assert!(
        query_coverage(&recovered)
            .unwrap()
            .contains("spec alpha — Revised title")
    );
    assert!(!apply_expected(&mut recovered, &expected).unwrap().changed());
    assert_eq!(index_model().export(&recovered).unwrap(), bytes);
}

#[test]
fn extra_schemas_keep_their_original_role_names_and_fallback_labels() {
    let dir = make_fixture("extra-schema");
    let (mut store, expected) = fresh_store_with_state(&dir.path);
    let spec = id_of(&store, ENTITY, &expected.entities[&key("spec", "alpha")]);
    let fact = id_of(&store, FACT, &expected.facts[&key("spec:alpha", "title")]);
    let labels = Links::new("custom.label", "item", "label");
    labels
        .register_roles(&mut store, ENTITY.role(), FACT.role())
        .unwrap();
    labels
        .insert(&mut store, spec, fact, Provenance::Declared)
        .unwrap();
    let bytes = index_model().export(&store).unwrap();
    let recovered = index_model().recover(&bytes, &store_id().unwrap()).unwrap();
    assert_eq!(
        query_relations(&recovered, "custom.label").unwrap(),
        format!(
            "custom.label item=spec:alpha label=#{} provenance=declared\n",
            fact.as_raw()
        )
    );
    assert_eq!(
        query_relations(&recovered, "custom.missing")
            .unwrap_err()
            .reason,
        Reason::UnknownSchema
    );
    // Extra schemas are queryable, but cannot be synchronized by update.
    assert_eq!(
        check_drift(&recovered, &expected).unwrap_err().reason,
        Reason::Schema
    );
}

#[test]
fn index_rejects_incompatible_declarations_even_without_matching_rows() {
    use crate::model::{self, Expected};
    use meros::{AlgebraicAnnotation, Multiplicity};

    let mut expected = Expected::default();
    let a = expected.add_entity("package", "a", "").unwrap();
    let b = expected.add_entity("package", "b", "").unwrap();
    let c = expected.add_entity("package", "c", "").unwrap();
    expected
        .add_relation(model::DEPENDS_ON, &a, &b, Provenance::Observed)
        .unwrap();
    expected
        .add_relation(model::DEPENDS_ON, &b, &c, Provenance::Observed)
        .unwrap();

    let dir = temp_dir("incompatible-declarations");
    let registry = index_model().registry();
    use meros::SchemaMismatch::*;
    for (case, affected, mismatch) in [
        ("wrong-target", VALIDATES, Target { role: "spec" }),
        ("wrong-source", VALIDATES, Target { role: "test" }),
        (
            "optional",
            VALIDATES,
            meros::SchemaMismatch::Multiplicity { role: "spec" },
        ),
        ("extra-role", VALIDATES, Roles),
        ("no-rule", DEPENDS_ON, Algebra),
        ("reversed-rule", DEPENDS_ON, Algebra),
        ("extra-rule", VALIDATES, Algebra),
    ] {
        let mut store = BoundStore::new(store_id().unwrap());
        ENTITY.register(&mut store).unwrap();
        FACT.register(&mut store).unwrap();
        for links in model::RELATIONS {
            if links.schema() != VALIDATES {
                links
                    .register_roles(&mut store, ENTITY.role(), ENTITY.role())
                    .unwrap();
                continue;
            }
            let mut roles = vec![
                ("test", ENTITY.role(), Multiplicity::ExactlyOne),
                ("spec", ENTITY.role(), Multiplicity::ExactlyOne),
            ];
            match case {
                "wrong-target" => roles[1].1 = FACT.role(),
                "wrong-source" => roles[0].1 = FACT.role(),
                "optional" => roles[1].2 = Multiplicity::AtMostOne,
                "extra-role" => roles.push(("extra", ENTITY.role(), Multiplicity::ZeroOrMore)),
                _ => {}
            }
            store.register_schema(VALIDATES, roles).unwrap();
        }
        if case != "no-rule" {
            let rule = if case == "reversed-rule" {
                AlgebraicAnnotation::Transitive {
                    r_from: "dependency".into(),
                    r_to: "dependent".into(),
                }
            } else {
                model::transitive_rule()
            };
            store.declare_algebra(DEPENDS_ON, rule).unwrap();
        }
        if case == "extra-rule" {
            store
                .declare_algebra(
                    VALIDATES,
                    AlgebraicAnnotation::Transitive {
                        r_from: "test".into(),
                        r_to: "spec".into(),
                    },
                )
                .unwrap();
        }

        let path = dir.path.join(case);
        assert!(save_state(&path, &store).is_err());
        assert!(!path.exists());
        // Deliberately bypass model validation to simulate an incompatible CSR.
        fs::write(&path, store.export(registry).unwrap()).unwrap();
        let bytes = fs::read(&path).unwrap();
        let err = load_state(&path)
            .err()
            .unwrap_or_else(|| panic!("accepted {case}"));
        assert_eq!(err.reason, Reason::Declaration(mismatch));
        assert!(
            matches!(err.source().unwrap().downcast_ref::<meros::ModelError>(),
            Some(meros::ModelError::Schema {schema, reason}) if schema == affected && *reason == mismatch),
            "{case}"
        );
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert!(index_model().validate(&store).is_err(), "{case}");
        assert!(query_summary(&store).is_err(), "{case}");
        if affected == VALIDATES {
            assert!(query_coverage(&store).is_err(), "{case}");
        }
        assert!(check_drift(&store, &expected).is_err(), "{case}");
        assert!(apply_expected(&mut store, &expected).is_err(), "{case}");
        assert_eq!(store.export(registry).unwrap(), bytes, "{case}");
    }
}

#[test]
fn recovery_preserves_local_ids_but_rebuilding_only_preserves_business_keys() {
    let dir = make_fixture("rebuild");
    let (store, expected) = fresh_store_with_state(&dir.path);
    let bytes = index_model().export(&store).unwrap();
    let recovered = index_model().recover(&bytes, &store_id().unwrap()).unwrap();

    // Force a different allocation order even though the store ID and inputs match.
    let mut rebuilt = new_state().unwrap();
    for fact in expected.facts.values().rev() {
        rebuilt.insert(fact.clone(), Provenance::Observed).unwrap();
    }
    for entity in expected.entities.values().rev() {
        rebuilt
            .insert(entity.clone(), Provenance::Observed)
            .unwrap();
    }
    let stats = apply_expected(&mut rebuilt, &expected).unwrap();
    assert_eq!((stats.inserted_entities, stats.inserted_facts), (0, 0));
    assert!(check_drift(&rebuilt, &expected).unwrap().is_empty());
    let local = ENTITY.index_by(&store, IndexEntity::key).unwrap();
    let restored = ENTITY.index_by(&recovered, IndexEntity::key).unwrap();
    let remapped = ENTITY.index_by(&rebuilt, IndexEntity::key).unwrap();
    for key in expected.entities.keys() {
        assert_eq!(restored.id(key), local.id(key));
        let id = remapped.id(key).unwrap();
        assert_eq!(
            rebuilt.get::<IndexEntity>(id).unwrap(),
            &expected.entities[key]
        );
        assert_eq!(remapped.key(id), Some(key));
    }
    let first = expected.entities.first_key_value().unwrap().0;
    let old = local.id(first).unwrap();
    assert_ne!(remapped.id(first), Some(old));
    assert!(rebuilt.get::<IndexFact>(old).is_ok());
    assert_eq!(
        query_coverage(&recovered).unwrap(),
        query_coverage(&rebuilt).unwrap()
    );
    assert_eq!(
        query_checks(&recovered).unwrap(),
        query_checks(&rebuilt).unwrap()
    );
}

#[test]
fn merge_rebinds_dependencies_and_rederives_across_snapshot_boundaries() {
    let dir = temp_dir("merge");
    let left = dir.path.join("left.csr");
    let right = dir.path.join("right.csr");
    let out = dir.path.join("out.csr");
    let reversed = dir.path.join("reversed.csr");
    let full = make_fixture("full");
    let (fresh, expected) = fresh_store_with_state(&full.path);

    // Each independent scan observes just one half of a -> b -> c.
    for (path, missing) in [(&left, "b"), (&right, "a")] {
        let repo = make_fixture("half");
        let manifest = repo.path.join(format!("crates/{missing}/Cargo.toml"));
        let text = fs::read_to_string(&manifest).unwrap();
        write_file(&manifest, text.split_once("[dependencies]").unwrap().0);
        if path == &left {
            fs::remove_file(repo.path.join(".agents/context/note.md")).unwrap();
        } else {
            fs::remove_file(repo.path.join("specs/beta.md")).unwrap();
        }
        let (store, _) = fresh_store_with_state(&repo.path);
        assert_eq!(derived_count(&store).unwrap(), 0);
        save_state(path, &store).unwrap();
    }
    let a = &expected.entities[&key("package", "a")];
    assert_ne!(
        id_of(&load_state(&left).unwrap(), ENTITY, a),
        id_of(&load_state(&right).unwrap(), ENTITY, a)
    );
    let before = [fs::read(&left).unwrap(), fs::read(&right).unwrap()];
    merge_states(&left, &right, &out).unwrap();
    merge_states(&right, &left, &reversed).unwrap();
    let merged = load_state(&out).unwrap();
    assert!(check_drift(&merged, &expected).unwrap().is_empty());
    assert_eq!(derived_count(&merged).unwrap(), 1);
    let bytes = fs::read(&out).unwrap();
    assert_eq!(bytes, fs::read(&reversed).unwrap());
    assert_eq!(bytes, index_model().export(&fresh).unwrap());
    let repeat = dir.path.join("repeat.csr");
    merge_states(&out, &left, &repeat).unwrap();
    assert_eq!(fs::read(&repeat).unwrap(), bytes);
    assert!(merge_states(&left, &right, &left).is_err());
    let occupied = dir.path.join("occupied");
    fs::write(&occupied, "prior").unwrap();
    assert!(merge_states(&left, &right, &occupied).is_err());
    assert_eq!(fs::read(&occupied).unwrap(), b"prior");
    let candidate = dir.path.join("safe.csr");
    let staging = dir
        .path
        .join(format!("safe.csr.merge.{}.tmp", std::process::id()));
    fs::write(&staging, "untouched").unwrap();
    assert!(merge_states(&left, &right, &candidate).is_err());
    assert!(!candidate.exists());
    assert_eq!(fs::read(&staging).unwrap(), b"untouched");
    assert_eq!(
        [fs::read(&left).unwrap(), fs::read(&right).unwrap()],
        before
    );
}

#[test]
fn merge_refuses_conflicting_observations_without_creating_output() {
    let dir = temp_dir("conflict");
    let repo = make_fixture("source");
    let left = dir.path.join("left.csr");
    let right = dir.path.join("right.csr");
    let out = dir.path.join("out.csr");
    let (base, _) = fresh_store_with_state(&repo.path);
    save_state(&left, &base).unwrap();

    for case in ["entity", "fact", "provenance"] {
        let mut expected = scan_repo(&repo.path).unwrap();
        match case {
            "entity" => {
                expected
                    .entities
                    .get_mut(&key("spec", "alpha"))
                    .unwrap()
                    .path = "new.md".into()
            }
            "fact" => {
                expected
                    .facts
                    .get_mut(&key("spec:alpha", "title"))
                    .unwrap()
                    .value = "new".into()
            }
            _ => expected.direct.values_mut().next().unwrap().provenance = Provenance::Declared,
        }
        let mut other = new_state().unwrap();
        apply_expected(&mut other, &expected).unwrap();
        save_state(&right, &other).unwrap();
        let before = [fs::read(&left).unwrap(), fs::read(&right).unwrap()];
        for (a, b) in [(&left, &right), (&right, &left)] {
            let error = merge_states(a, b, &out).unwrap_err();
            assert_eq!(error.role, Some(Role::Right));
            let reason = match case {
                "entity" => Reason::EntityConflict(key("spec", "alpha")),
                "fact" => Reason::FactConflict(key("spec:alpha", "title")),
                _ => Reason::ProvenanceConflict(Box::new(
                    expected.direct.keys().next().unwrap().clone(),
                )),
            };
            assert_eq!(error.reason, reason);
            assert!(!out.exists());
        }
        assert_eq!(
            [fs::read(&left).unwrap(), fs::read(&right).unwrap()],
            before
        );
    }
}

#[test]
fn merge_rejects_ambiguous_keys_and_objects_it_cannot_preserve() {
    let repo = make_fixture("ambiguous");
    let dir = temp_dir("inputs");
    let left = dir.path.join("base.csr");
    let right = dir.path.join("other.csr");
    let out = dir.path.join("out.csr");
    let (base, expected) = fresh_store_with_state(&repo.path);
    save_state(&left, &base).unwrap();

    for (case, reason) in [
        ("entity", Reason::DuplicateEntity),
        ("fact", Reason::DuplicateFact),
        (
            "parallel",
            Reason::ProvenanceConflict(Box::new(
                expected
                    .direct
                    .keys()
                    .find(|r| r.schema == VALIDATES)
                    .unwrap()
                    .clone(),
            )),
        ),
        ("scope", Reason::Scope),
        ("extension", Reason::Schema),
    ] {
        let mut other = load_state(&left).unwrap();
        match case {
            "entity" => {
                let alpha = &expected.entities[&key("spec", "alpha")];
                other.insert(alpha.clone(), Provenance::Observed).unwrap();
            }
            "fact" => {
                let title = &expected.facts[&key("spec:alpha", "title")];
                other.insert(title.clone(), Provenance::Observed).unwrap();
            }
            "parallel" => {
                let links = crate::model::VALIDATES;
                let row = links.strict_edges(&other).unwrap()[0];
                let source = match other.provenance_of(row.relation).unwrap() {
                    Provenance::Observed => Provenance::Declared,
                    _ => Provenance::Observed,
                };
                links
                    .insert(&mut other, row.source, row.target, source)
                    .unwrap();
            }
            "scope" => {
                other.create_scope([], Provenance::Declared).unwrap();
            }
            _ => {
                Links::new("custom.label", "item", "label")
                    .register_roles(&mut other, ENTITY.role(), FACT.role())
                    .unwrap();
            }
        }
        save_state(&right, &other).unwrap();
        let error = merge_states(&left, &right, &out).unwrap_err();
        assert_eq!(error.role, Some(Role::Right));
        assert_eq!(error.reason, reason);
        assert!(!out.exists());
    }
}

#[test]
fn merge_prefers_a_direct_dependency_over_a_previous_derivation() {
    let repo = make_fixture("direct");
    let dir = temp_dir("lineage");
    let left = dir.path.join("left.csr");
    let right = dir.path.join("right.csr");
    let out = dir.path.join("merged.csr");
    let (store, mut expected) = fresh_store_with_state(&repo.path);
    save_state(&left, &store).unwrap();
    assert_eq!(derived_count(&store).unwrap(), 1);

    let a = key("package", "a");
    let c = key("package", "c");
    let mut direct = new_state().unwrap();
    // Reverse both object allocation and role order, and repeat the observation.
    let to = direct
        .insert(expected.entities[&c].clone(), Provenance::Observed)
        .unwrap();
    let from = direct
        .insert(expected.entities[&a].clone(), Provenance::Observed)
        .unwrap();
    for _ in 0..2 {
        direct
            .insert_relation(
                DEPENDS_ON,
                &[("dependency", to), ("dependent", from)],
                Provenance::Observed,
            )
            .unwrap();
    }
    save_state(&right, &direct).unwrap();

    merge_states(&left, &right, &out).unwrap();
    let merged = load_state(&out).unwrap();
    expected
        .add_relation(crate::model::DEPENDS_ON, &a, &c, Provenance::Observed)
        .unwrap();
    assert_eq!(derived_count(&merged).unwrap(), 0);
    assert!(check_drift(&merged, &expected).unwrap().is_empty());
}

#[test]
fn task_selections_use_every_package_and_stop_at_the_argument_separator() {
    let dir = make_fixture("selections");
    write_file(
        &dir.path.join("xtask/tasks.toml"),
        "[tasks.libs]\nargv=['cargo','test','--lib','-pa','--package=c','-p','a']\n\
         [tasks.other]\nargv=['cargo','test','--package','b','--test=spec_a','--example=ex_a']\n\
         [tasks.args]\nargv=['cargo','test','--','--lib','--test','spec_a']\n",
    );
    let (store, _) = fresh_store_with_state(&dir.path);
    assert_eq!(
        query_checks(&store).unwrap(),
        "checks with targets:\n  libs -> target.lib:a, target.lib:c_lib\nchecks without targets:\n  args\n  other\n"
    );
}

#[test]
fn stale_lineage_is_rebuilt_even_when_dependency_keys_are_unchanged() {
    let dir = make_fixture("stale-lineage");
    let (mut store, expected) = fresh_store_with_state(&dir.path);
    let links = crate::model::DEPENDS_ON;
    let direct = links
        .strict_edges(&store)
        .unwrap()
        .into_iter()
        .find(|edge| store.provenance_of(edge.relation) == Some(Provenance::Observed))
        .unwrap();
    store.remove(direct.relation).unwrap();
    links
        .insert(
            &mut store,
            direct.source,
            direct.target,
            Provenance::Observed,
        )
        .unwrap();

    // Meros permits historical inputs in CSR. A current index needs live references.
    let path = dir.path.join("historical.csr");
    save_state(&path, &store).unwrap();
    let mut recovered = load_state(&path).unwrap();
    assert!(
        check_drift(&recovered, &expected)
            .unwrap()
            .iter()
            .any(|d| matches!(d, Drift::Lineage(r) if r.schema == DEPENDS_ON))
    );
    let stats = apply_expected(&mut recovered, &expected).unwrap();
    assert_eq!((stats.removed_relations, stats.derived_relations), (1, 1));
    assert!(check_drift(&recovered, &expected).unwrap().is_empty());
    assert!(!apply_expected(&mut recovered, &expected).unwrap().changed());
}

#[test]
fn snapshot_staging_never_clobbers_an_existing_file() {
    let dir = temp_dir("staging");
    let path = dir.path.join("state.csr");
    let temp = dir
        .path
        .join(format!("state.csr.tmp.{}", std::process::id()));
    fs::write(&path, "previous").unwrap();
    fs::write(&temp, "occupied").unwrap();
    assert!(save_state(&path, &new_state().unwrap()).is_err());
    assert_eq!(fs::read(path).unwrap(), b"previous");
    assert_eq!(fs::read(temp).unwrap(), b"occupied");
}

#[test]
fn unsupported_observations_remain_queryable_and_untouched() {
    let dir = make_fixture("unsupported");
    let (store, expected) = fresh_store_with_state(&dir.path);
    let original = dir.path.join("original.csr");
    let path = dir.path.join("other.csr");
    let out = dir.path.join("merged.csr");
    save_state(&original, &store).unwrap();

    for case in [
        Reason::UnobservedEntity,
        Reason::UnobservedFact,
        Reason::Scope,
    ] {
        let mut other = load_state(&original).unwrap();
        match case {
            Reason::UnobservedEntity => {
                let alpha = &expected.entities[&key("spec", "alpha")];
                let id = id_of(&other, ENTITY, alpha);
                other
                    .update_payload(id, alpha.clone(), Provenance::Declared)
                    .unwrap();
            }
            Reason::UnobservedFact => {
                let title = &expected.facts[&key("spec:alpha", "title")];
                let id = id_of(&other, FACT, title);
                other
                    .update_payload(id, title.clone(), Provenance::Declared)
                    .unwrap();
            }
            _ => {
                other.create_scope([], Provenance::Declared).unwrap();
            }
        }
        save_state(&path, &other).unwrap();
        let bytes = fs::read(&path).unwrap();
        let loaded = load_state(&path).unwrap();
        assert_eq!(
            query_coverage(&loaded).unwrap(),
            query_coverage(&store).unwrap()
        );
        assert_eq!(check_drift(&loaded, &expected).unwrap_err().reason, case);
        assert_eq!(
            crate::update_index(&dir.path, &path).unwrap_err().reason,
            case
        );
        let failure = merge_states(&original, &path, &out).unwrap_err();
        assert_eq!(failure.reason, case);
        assert_eq!(failure.role, Some(Role::Right));
        assert!(!out.exists());
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
}

#[test]
fn empty_program_and_failed_publication_preserve_prior_files() {
    let dir = make_fixture("invalid-task");
    let state = dir.path.join("index.csr");
    crate::update_index(&dir.path, &state).unwrap();
    let bytes = fs::read(&state).unwrap();
    for argv in ["[]", "['  ']", "[3]"] {
        write_file(
            &dir.path.join("xtask/tasks.toml"),
            &format!("[tasks.bad]\nargv={argv}\n"),
        );
        assert!(crate::update_index(&dir.path, &state).is_err());
        assert_eq!(fs::read(&state).unwrap(), bytes);
    }

    let out = dir.path.join("occupied");
    fs::create_dir(&out).unwrap();
    assert!(crate::model::write_json(&state, &out, b"json").is_err());
    assert!(out.is_dir());
    assert!(
        !dir.path
            .join(format!("occupied.tmp.{}", std::process::id()))
            .exists()
    );
    assert_eq!(fs::read(state).unwrap(), bytes);
}

#[test]
fn io_and_model_sources_survive_the_input_boundary() {
    use meros::{CodecError, ModelError};
    use std::io;

    let dir = temp_dir("read");
    let input = dir.path.join("PRIVATE");
    let out = dir.path.join("out");
    let missing = load_state(&input).err().unwrap();
    assert_eq!(missing.role, Some(Role::State));
    assert_eq!(missing.reason, Reason::StateMissing);
    assert_eq!(
        missing
            .source()
            .unwrap()
            .downcast_ref::<io::Error>()
            .unwrap()
            .kind(),
        io::ErrorKind::NotFound
    );

    fs::write(&input, b"x").unwrap();
    let truncated = merge_states(&input, &out, &out).unwrap_err();
    assert_eq!(truncated.role, Some(Role::Left));
    assert_eq!(truncated.reason, Reason::StateTruncated);
    let source = truncated.source().unwrap();
    assert!(matches!(
        source.downcast_ref::<ModelError>(),
        Some(ModelError::Codec(CodecError::Truncated))
    ));
    assert_eq!(
        source.source().unwrap().downcast_ref::<CodecError>(),
        Some(&CodecError::Truncated)
    );
    assert!(!out.exists());
    assert_eq!(fs::read(input).unwrap(), b"x");
}

#[test]
fn failed_reporting_retains_saved_and_unconfirmed_outcomes() {
    use crate::diagnostic::{Cli, Report};
    use crate::model::Published;
    use std::{io, process::ExitCode};

    let cli = Cli {
        json: true,
        operation: "merge",
        query: None,
    };
    let mut stderr = Vec::new();
    let saved = Report::Saved(
        "receipt".into(),
        Published {
            changed: None,
            cleanup: Some(io::Error::other("PRIVATE cleanup error")),
        },
    );
    let exit = cli.finish(Ok(saved), &mut [][..], &mut stderr);
    assert_eq!(exit, ExitCode::FAILURE);
    let failure: serde_json::Value = serde_json::from_slice(&stderr).unwrap();
    assert_eq!(
        failure,
        serde_json::json!({
            "code":"repo_index.stdout", "stage":"stdout", "outcome":"saved",
            "operation":"merge", "action":"check_output", "warning":"repo_index.cleanup",
        })
    );

    stderr.clear();
    let unknown = Reason::Publish
        .caused_by(io::Error::other("PRIVATE"))
        .at(Role::Out);
    let mut stdout = Vec::new();
    let exit = cli.finish(Err(unknown), &mut stdout, &mut stderr);
    assert_eq!(exit, ExitCode::FAILURE);
    assert!(stdout.is_empty());
    let failure: serde_json::Value = serde_json::from_slice(&stderr).unwrap();
    assert_eq!(
        failure,
        serde_json::json!({
            "code":"repo_index.publish", "stage":"publish", "outcome":"unknown",
            "role":"out", "operation":"merge", "action":"verify_output",
        })
    );
}

#[test]
fn saved_update_reports_whether_it_published_when_stdout_fails() {
    use crate::diagnostic::Cli;
    let dir = make_fixture("update-receipt");
    let path = dir.path.join("state");
    let args = vec![
        "--state".into(),
        path.to_str().unwrap().into(),
        "--repo".into(),
        dir.path.to_str().unwrap().into(),
    ];
    for changed in [true, false] {
        let mut cli = Cli {
            json: true,
            operation: "update",
            query: None,
        };
        let mut stderr = Vec::new();
        let result = crate::run(&mut cli, &args);
        let exit = cli.finish(result, &mut [][..], &mut stderr);
        assert_eq!(exit, std::process::ExitCode::FAILURE);
        let report: serde_json::Value = serde_json::from_slice(&stderr).unwrap();
        assert_eq!(report["code"], "repo_index.stdout");
        assert_eq!(report["outcome"], "saved");
        assert_eq!(report["changed"], changed);
        assert!(load_state(&path).is_ok());
    }
}

#[test]
fn strict_reads_keep_the_first_relation_and_original_source() {
    use crate::error::Failure;
    use meros::{MerosError, Multiplicity::ZeroOrMore, RoleTarget::Any, StrictEdgeError};

    let mut store = Store::new();
    let links = Links::new("example", "from", "to");
    let setup = Failure::from(links.strict_edges(&store).unwrap_err());
    assert_eq!(setup.reason, Reason::StrictEdge(None));
    store
        .register_schema(
            "example",
            [("from", Any, ZeroOrMore), ("to", Any, ZeroOrMore)],
        )
        .unwrap();
    let object = store
        .create_scope([], Provenance::Declared)
        .unwrap()
        .object_id();
    let first = store
        .insert_relation("example", &[("from", object)], Provenance::Declared)
        .unwrap();
    store
        .insert_relation("example", &[("to", object)], Provenance::Declared)
        .unwrap();
    let failure = Failure::from(links.strict_edges(&store).unwrap_err());
    assert_eq!(failure.reason, Reason::StrictEdge(Some(first.object_id())));
    let source = failure
        .source()
        .unwrap()
        .downcast_ref::<StrictEdgeError>()
        .unwrap();
    assert_eq!(source.relation, Some(first.object_id()));
    assert!(
        matches!(source.source().unwrap().downcast_ref::<MerosError>(),
        Some(MerosError::MissingRole {role, ..}) if role == "to")
    );
}
