//! Queries over recovered Core state and deterministic JSON exchange.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use meros::{AlgebraicAnnotation, BoundStore, MerosError, ObjectId, Store};
use serde_json::{Value, json};

use crate::model::{
    AppResult, BusinessKey, CHECKED_BY, ENTITY, Expected, FACT, IndexEntity, RELATIONS, RecordIds,
    STORE_ID, VALIDATES, collect_existing, expected_derived_keys, index_edges, io_error,
    relation_schemas, transitive_rule,
};

#[derive(Default)]
pub struct Counts {
    pub entities: usize,
    pub facts: usize,
    pub relations: usize,
}

fn sorted_entities(store: &Store) -> AppResult<Vec<(ObjectId, &IndexEntity)>> {
    let mut rows = ENTITY.iter(store).collect::<Result<Vec<_>, _>>()?;
    rows.sort_by(|a, b| {
        (&a.1.kind, &a.1.name, &a.1.path, a.0).cmp(&(&b.1.kind, &b.1.name, &b.1.path, b.0))
    });
    Ok(rows)
}

fn names_of_kind<'a>(store: &'a Store, kind: &str) -> AppResult<Vec<(ObjectId, &'a str)>> {
    let mut names = Vec::new();
    for row in ENTITY.iter(store) {
        let (id, entity) = row?;
        if entity.kind == kind {
            names.push((id, entity.name.as_str()));
        }
    }
    names.sort_by_key(|(_, name)| *name);
    Ok(names)
}

fn entity_label(store: &Store, id: ObjectId) -> AppResult<String> {
    let entity = store.get::<IndexEntity>(id)?;
    Ok(format!("{}:{}", entity.kind, entity.name))
}

fn rule_label(rule: &AlgebraicAnnotation) -> String {
    let AlgebraicAnnotation::Transitive { r_from, r_to } = rule;
    format!("transitive({r_from}->{r_to})")
}

pub fn state_counts(store: &Store) -> AppResult<Counts> {
    let mut relations = 0;
    for schema in relation_schemas() {
        relations += store.relations_of(schema)?.count();
    }
    Ok(Counts {
        entities: store.objects_of_type(ENTITY.key()).count(),
        facts: store.objects_of_type(FACT.key()).count(),
        relations,
    })
}

pub fn query_summary(store: &BoundStore) -> AppResult<String> {
    let mut entity_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for row in ENTITY.iter(store) {
        let (_, entity) = row?;
        *entity_counts.entry(&entity.kind).or_default() += 1;
    }
    let facts = store.objects_of_type(FACT.key()).count();
    let mut relation_counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut total_relations = 0;
    for links in RELATIONS {
        let count = index_edges(store, links)?.len();
        total_relations += count;
        relation_counts.insert(links.schema(), count);
    }
    let mut out = String::new();
    let _ = writeln!(
        &mut out,
        "store_id: {}",
        String::from_utf8_lossy(store.store_id().as_bytes())
    );
    let _ = writeln!(&mut out, "revision: {}", store.revision().as_u64());
    let _ = writeln!(
        &mut out,
        "entities: {}",
        entity_counts.values().sum::<usize>()
    );
    for (kind, count) in &entity_counts {
        let _ = writeln!(&mut out, "  {kind}: {count}");
    }
    let _ = writeln!(&mut out, "facts: {facts}");
    let _ = writeln!(&mut out, "relations: {total_relations}");
    for (schema, count) in &relation_counts {
        let _ = writeln!(&mut out, "  {schema}: {count}");
    }
    Ok(out)
}

pub fn query_coverage(store: &Store) -> AppResult<String> {
    let mut titles = BTreeMap::new();
    for row in FACT.iter(store) {
        let (_, fact) = row?;
        if fact.kind == "title" {
            titles
                .entry(fact.subject.as_str())
                .or_insert(fact.value.as_str());
        }
    }
    let mut tests_by_spec = BTreeMap::<_, BTreeMap<_, _>>::new();
    for edge in index_edges(store, VALIDATES)? {
        let test = store.get::<IndexEntity>(edge.source)?;
        tests_by_spec
            .entry(edge.target)
            .or_default()
            .insert(&test.name, edge.source);
    }
    let mut checks_by_test = BTreeMap::<_, BTreeSet<_>>::new();
    for edge in index_edges(store, CHECKED_BY)? {
        let check = store.get::<IndexEntity>(edge.source)?;
        checks_by_test
            .entry(edge.target)
            .or_default()
            .insert(check.name.as_str());
    }
    let mut out = String::new();
    for (spec_id, spec) in names_of_kind(store, "spec")? {
        let subject = format!("spec:{spec}");
        let title = titles.get(subject.as_str()).copied().unwrap_or(spec);
        let _ = writeln!(&mut out, "spec {spec} — {title}");
        let tests = tests_by_spec.remove(&spec_id).unwrap_or_default();
        if tests.is_empty() {
            let _ = writeln!(&mut out, "  (no validating tests)");
            continue;
        }
        for (test_name, test_id) in tests {
            let _ = writeln!(&mut out, "  test {test_name}");
            if let Some(checks) = checks_by_test.get(&test_id) {
                let names = checks.iter().copied().collect::<Vec<_>>().join(", ");
                let _ = writeln!(&mut out, "    checks: {names}");
            } else {
                let _ = writeln!(&mut out, "    checks: (none)");
            }
        }
    }
    if out.is_empty() {
        out.push_str("(no specs)\n");
    }
    Ok(out)
}

pub fn query_checks(store: &Store) -> AppResult<String> {
    let mut targets_by_check = BTreeMap::<_, BTreeSet<_>>::new();
    for edge in index_edges(store, CHECKED_BY)? {
        targets_by_check
            .entry(edge.source)
            .or_default()
            .insert(entity_label(store, edge.target)?);
    }
    let mut covered = Vec::new();
    let mut uncovered = Vec::new();
    for (check_id, check) in names_of_kind(store, "check")? {
        let targets = targets_by_check.remove(&check_id).unwrap_or_default();
        if targets.is_empty() {
            uncovered.push(format!("  {check}"));
        } else {
            covered.push(format!(
                "  {check} -> {}",
                targets.into_iter().collect::<Vec<_>>().join(", ")
            ));
        }
    }
    let mut out = String::new();
    let _ = writeln!(&mut out, "checks with targets:");
    if covered.is_empty() {
        let _ = writeln!(&mut out, "  (none)");
    }
    for line in covered {
        let _ = writeln!(&mut out, "{line}");
    }
    let _ = writeln!(&mut out, "checks without targets:");
    if uncovered.is_empty() {
        let _ = writeln!(&mut out, "  (none)");
    }
    for line in uncovered {
        let _ = writeln!(&mut out, "{line}");
    }
    Ok(out)
}

pub fn query_entities(store: &Store, kind_filter: Option<&str>) -> AppResult<String> {
    let mut out = String::new();
    for (id, entity) in sorted_entities(store)? {
        if kind_filter.is_some_and(|kind| kind != entity.kind) {
            continue;
        }
        let _ = writeln!(
            &mut out,
            "{}\t{}\t{}\t{}",
            id.as_raw(),
            entity.kind,
            entity.name,
            entity.path
        );
    }
    if out.is_empty() {
        out.push_str("(no entities)\n");
    }
    Ok(out)
}

pub fn query_relations(store: &Store, schema: &str) -> AppResult<String> {
    if store.schema(schema).is_none() {
        return Err(io_error(format!("unknown schema '{schema}'")));
    }
    let links = RELATIONS.into_iter().find(|links| links.schema() == schema);
    let ids: Vec<_> = match links {
        Some(links) => index_edges(store, links)?
            .into_iter()
            .map(|edge| edge.relation)
            .collect(),
        None => store.relations_of(schema)?.collect(),
    };
    let mut lines = Vec::new();
    for relation in ids {
        let provenance = store
            .provenance_of(relation)
            .ok_or(MerosError::NotFound(relation))?;
        let mut parts = Vec::new();
        for (role, object) in store.bindings_of(relation)? {
            // Additional schemas may refer to non-entity objects.
            let label = if links.is_none() && store.type_key(object) != Some(ENTITY.key()) {
                format!("#{}", object.as_raw())
            } else {
                entity_label(store, object)?
            };
            parts.push(format!("{role}={label}"));
        }
        let mut line = format!("{schema} {} provenance={provenance}", parts.join(" "));
        if let Some(lineage) = store.lineage_of(relation) {
            let inputs = lineage
                .inputs()
                .iter()
                .map(|id| format!("#{}", id.as_raw()))
                .collect::<Vec<_>>()
                .join(",");
            let _ = write!(
                &mut line,
                " lineage={} inputs=[{inputs}] produced_at={}",
                rule_label(lineage.rule()),
                lineage.produced_at().as_u64()
            );
        }
        lines.push(line);
    }
    lines.sort();
    if lines.is_empty() {
        Ok("(no relations)\n".to_owned())
    } else {
        Ok(format!("{}\n", lines.join("\n")))
    }
}

pub fn export_json(store: &BoundStore) -> AppResult<Value> {
    let entities_json: Vec<Value> = sorted_entities(store)?
        .into_iter()
        .map(|(id, entity)| {
            json!({
                "id": id.as_raw(),
                "kind": entity.kind,
                "name": entity.name,
                "path": entity.path,
            })
        })
        .collect();

    let mut facts = FACT.iter(store).collect::<Result<Vec<_>, _>>()?;
    facts.sort_by(|a, b| (&a.1.subject, &a.1.kind, a.0).cmp(&(&b.1.subject, &b.1.kind, b.0)));
    let facts_json: Vec<Value> = facts
        .iter()
        .map(|(id, fact)| {
            json!({
                "id": id.as_raw(),
                "subject": fact.subject,
                "kind": fact.kind,
                "value": fact.value,
            })
        })
        .collect();

    let mut relation_entries: Vec<(String, String, u64, Value)> = Vec::new();
    for links in RELATIONS {
        let schema = links.schema();
        for edge in index_edges(store, links)? {
            let relation = edge.relation;
            let provenance = store
                .provenance_of(relation)
                .ok_or(MerosError::NotFound(relation))?
                .to_string();
            // Keep the stored order, including snapshots written target first.
            let mut bindings = Vec::new();
            let mut roles: BTreeMap<String, Vec<String>> = BTreeMap::new();
            let mut sort_bindings = Vec::new();
            for (role, object) in store.bindings_of(relation)? {
                let target = entity_label(store, object)?;
                sort_bindings.push(format!("{role}={target}"));
                roles
                    .entry(role.to_owned())
                    .or_default()
                    .push(target.clone());
                bindings.push(json!({
                    "role": role,
                    "target_id": object.as_raw(),
                    "target": target,
                }));
            }
            let lineage = match store.lineage_of(relation) {
                Some(lineage) => {
                    let inputs: Vec<u64> = lineage.inputs().iter().map(|id| id.as_raw()).collect();
                    let (r_from, r_to) = match lineage.rule() {
                        AlgebraicAnnotation::Transitive { r_from, r_to } => {
                            (r_from.to_string(), r_to.to_string())
                        }
                    };
                    json!({
                        "rule": "transitive",
                        "r_from": r_from,
                        "r_to": r_to,
                        "inputs": inputs,
                        "produced_at": lineage.produced_at().as_u64(),
                    })
                }
                None => Value::Null,
            };
            let value = json!({
                "id": relation.as_raw(),
                "schema": schema,
                "provenance": provenance,
                "bindings": bindings,
                "roles": roles,
                "lineage": lineage,
            });
            sort_bindings.sort();
            relation_entries.push((
                schema.to_owned(),
                sort_bindings.join(" "),
                relation.as_raw(),
                value,
            ));
        }
    }
    relation_entries.sort_by(|a, b| (&a.0, &a.1, a.2).cmp(&(&b.0, &b.1, b.2)));
    let relations_json: Vec<Value> = relation_entries.into_iter().map(|entry| entry.3).collect();

    Ok(json!({
        "format": "meros-repo-index-export-v1",
        "store_id": String::from_utf8_lossy(store.store_id().as_bytes()),
        "revision": store.revision().as_u64(),
        "entities": entities_json,
        "facts": facts_json,
        "relations": relations_json,
    }))
}

fn check_records<T: std::fmt::Debug + Eq + Send + Sync + 'static>(
    store: &Store,
    label: &str,
    records: &RecordIds,
    expected: &BTreeMap<BusinessKey, T>,
    drift: &mut Vec<String>,
) -> AppResult<()> {
    for (key, ids) in records {
        if ids.len() != 1 {
            drift.push(format!(
                "duplicate {label} {}:{} count={}",
                key.0,
                key.1,
                ids.len()
            ));
        }
    }
    for (key, value) in expected {
        let Some(ids) = records.get(key) else {
            drift.push(format!("missing {label} {}:{}", key.0, key.1));
            continue;
        };
        let actual = store.get::<T>(ids[0])?;
        if actual != value {
            drift.push(format!(
                "{label} payload differs for {}:{}: actual={actual:?} expected={value:?}",
                key.0, key.1,
            ));
        }
    }
    for key in records.keys() {
        if !expected.contains_key(key) {
            drift.push(format!("unexpected {label} {}:{}", key.0, key.1));
        }
    }
    Ok(())
}

pub fn check_drift(store: &BoundStore, expected: &Expected) -> AppResult<Vec<String>> {
    let mut drift = Vec::new();
    if store.store_id().as_bytes() != STORE_ID.as_bytes() {
        drift.push(format!("store_id differs from '{STORE_ID}'"));
    }
    let actual_schemas: BTreeSet<_> = store.schemas().collect();
    let expected_schemas = BTreeSet::from(relation_schemas());
    if actual_schemas != expected_schemas {
        drift.push(format!(
            "schema set differs: actual={actual_schemas:?} expected={expected_schemas:?}"
        ));
        if !expected_schemas.is_subset(&actual_schemas) {
            return Ok(drift);
        }
    }
    let existing = collect_existing(store)?;

    check_records(
        store,
        "entity",
        &existing.entities,
        &expected.entities,
        &mut drift,
    )?;
    check_records(store, "fact", &existing.facts, &expected.facts, &mut drift)?;

    for (key, expected_relation) in &expected.direct {
        match existing.direct.get(key) {
            None => drift.push(format!(
                "missing relation '{}' bindings={:?}",
                key.schema, key.bindings
            )),
            Some(records) => {
                if records.len() != 1 {
                    drift.push(format!(
                        "duplicate relation '{}' bindings={:?} count={}",
                        key.schema,
                        key.bindings,
                        records.len()
                    ));
                }
                let matching = records
                    .iter()
                    .any(|record| record.provenance == expected_relation.provenance);
                if !matching {
                    drift.push(format!(
                        "relation '{}' bindings={:?} provenance differs",
                        key.schema, key.bindings
                    ));
                }
            }
        }
    }
    for key in existing.direct.keys() {
        if !expected.direct.contains_key(key) {
            drift.push(format!(
                "unexpected relation '{}' bindings={:?}",
                key.schema, key.bindings
            ));
        }
    }

    let expected_derived = expected_derived_keys(expected);
    let revision = store.revision().as_u64();
    let rule = transitive_rule();
    for key in &expected_derived {
        match existing.derived.get(key) {
            None => drift.push(format!(
                "missing derived relation '{}' bindings={:?}",
                key.schema, key.bindings
            )),
            Some(records) => {
                if records.len() != 1 {
                    drift.push(format!(
                        "duplicate derived relation '{}' bindings={:?} count={}",
                        key.schema,
                        key.bindings,
                        records.len()
                    ));
                }
                for record in records {
                    match store.lineage_of(record.edge.relation) {
                        Some(lineage)
                            if lineage.rule() == &rule
                                && lineage.inputs().len() == 2
                                && lineage.produced_at().as_u64() <= revision => {}
                        _ => drift.push(format!(
                            "derived relation '{}' bindings={:?} has invalid or missing lineage",
                            key.schema, key.bindings
                        )),
                    }
                }
            }
        }
    }
    for key in existing.derived.keys() {
        if !expected_derived.contains(key) {
            drift.push(format!(
                "unexpected derived relation '{}' bindings={:?}",
                key.schema, key.bindings
            ));
        }
    }

    if revision == 0 && (!expected.entities.is_empty() || !expected.direct.is_empty()) {
        drift.push("revision is 0 for a non-empty indexed state".to_owned());
    }
    Ok(drift)
}

#[cfg(test)]
pub fn derived_count(store: &Store) -> AppResult<usize> {
    let mut count = 0;
    for schema in relation_schemas() {
        for relation in store.relations_of(schema)? {
            if store.provenance_of(relation) == Some(meros::Provenance::Derived) {
                count += 1;
            }
        }
    }
    Ok(count)
}
