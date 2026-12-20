//! Queries over recovered Core state and deterministic JSON exchange.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use meros_core::{AlgebraicAnnotation, BoundStore, ObjectId, Store};
use serde_json::{Value, json};

use crate::model::{
    AppResult, CHECKED_BY, ENTITY, EntityKey, Expected, FACT, IndexEntity, IndexFact,
    RELATION_SCHEMAS, STORE_ID, VALIDATES, collect_existing, expected_derived_keys, io_error,
    transitive_rule,
};

#[derive(Default)]
pub struct Counts {
    pub entities: usize,
    pub facts: usize,
    pub relations: usize,
}

fn entity_map(store: &Store) -> AppResult<BTreeMap<ObjectId, IndexEntity>> {
    let mut map = BTreeMap::new();
    for id in store.objects_of_type(ENTITY) {
        map.insert(id, store.get::<IndexEntity>(id)?.clone());
    }
    Ok(map)
}

fn fact_value(store: &Store, subject: &str, kind: &str) -> AppResult<Option<String>> {
    for id in store.objects_of_type(FACT) {
        let fact = store.get::<IndexFact>(id)?;
        if fact.subject == subject && fact.kind == kind {
            return Ok(Some(fact.value.clone()));
        }
    }
    Ok(None)
}

fn entity_label(map: &BTreeMap<ObjectId, IndexEntity>, id: ObjectId) -> String {
    match map.get(&id) {
        Some(entity) => format!("{}:{}", entity.kind, entity.name),
        None => format!("#{}", id.as_raw()),
    }
}

fn rule_label(rule: &AlgebraicAnnotation) -> String {
    let AlgebraicAnnotation::Transitive { r_from, r_to } = rule;
    format!("transitive({r_from}->{r_to})")
}

pub fn state_counts(store: &Store) -> AppResult<Counts> {
    let mut relations = 0;
    for schema in RELATION_SCHEMAS {
        relations += store.relations_of(schema)?.count();
    }
    Ok(Counts {
        entities: store.objects_of_type(ENTITY).count(),
        facts: store.objects_of_type(FACT).count(),
        relations,
    })
}

pub fn query_summary(store: &BoundStore) -> AppResult<String> {
    let mut entity_counts: BTreeMap<String, usize> = BTreeMap::new();
    for id in store.objects_of_type(ENTITY) {
        let entity = store.get::<IndexEntity>(id)?;
        *entity_counts.entry(entity.kind.clone()).or_default() += 1;
    }
    let facts = store.objects_of_type(FACT).count();
    let mut relation_counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut total_relations = 0;
    for schema in RELATION_SCHEMAS {
        let count = store.relations_of(schema)?.count();
        total_relations += count;
        relation_counts.insert(schema, count);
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
    let map = entity_map(store)?;
    let mut specs: Vec<(ObjectId, &IndexEntity)> = map
        .iter()
        .filter(|(_, entity)| entity.kind == "spec")
        .map(|(id, entity)| (*id, entity))
        .collect();
    specs.sort_by(|a, b| a.1.name.cmp(&b.1.name));
    let mut out = String::new();
    for (spec_id, spec) in specs {
        let title = fact_value(store, &format!("spec:{}", spec.name), "title")?
            .unwrap_or_else(|| spec.name.clone());
        let _ = writeln!(&mut out, "spec {} — {}", spec.name, title);
        let mut tests: BTreeMap<String, ObjectId> = BTreeMap::new();
        for relation in store.involving_role(VALIDATES, "spec", spec_id)? {
            for (role, object) in store.bindings_of(relation)? {
                if role == "test" {
                    let label = map
                        .get(&object)
                        .map(|entity| entity.name.clone())
                        .unwrap_or_else(|| format!("#{}", object.as_raw()));
                    tests.insert(label, object);
                }
            }
        }
        if tests.is_empty() {
            let _ = writeln!(&mut out, "  (no validating tests)");
            continue;
        }
        for (test_name, test_id) in tests {
            let _ = writeln!(&mut out, "  test {test_name}");
            let mut checks = BTreeSet::new();
            for relation in store.involving_role(CHECKED_BY, "target", test_id)? {
                for (role, object) in store.bindings_of(relation)? {
                    if role == "check"
                        && let Some(entity) = map.get(&object)
                    {
                        checks.insert(entity.name.clone());
                    }
                }
            }
            if checks.is_empty() {
                let _ = writeln!(&mut out, "    checks: (none)");
            } else {
                let _ = writeln!(
                    &mut out,
                    "    checks: {}",
                    checks.into_iter().collect::<Vec<_>>().join(", ")
                );
            }
        }
    }
    if out.is_empty() {
        out.push_str("(no specs)\n");
    }
    Ok(out)
}

pub fn query_checks(store: &Store) -> AppResult<String> {
    let map = entity_map(store)?;
    let mut checks: Vec<(ObjectId, &IndexEntity)> = map
        .iter()
        .filter(|(_, entity)| entity.kind == "check")
        .map(|(id, entity)| (*id, entity))
        .collect();
    checks.sort_by(|a, b| a.1.name.cmp(&b.1.name));
    let mut covered = Vec::new();
    let mut uncovered = Vec::new();
    for (check_id, check) in checks {
        let mut targets = BTreeSet::new();
        for relation in store.involving_role(CHECKED_BY, "check", check_id)? {
            for (role, object) in store.bindings_of(relation)? {
                if role == "target" {
                    targets.insert(entity_label(&map, object));
                }
            }
        }
        if targets.is_empty() {
            uncovered.push(format!("  {}", check.name));
        } else {
            covered.push(format!(
                "  {} -> {}",
                check.name,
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
    let mut entries: Vec<(ObjectId, IndexEntity)> = Vec::new();
    for id in store.objects_of_type(ENTITY) {
        let entity = store.get::<IndexEntity>(id)?.clone();
        if kind_filter.is_some_and(|kind| kind != entity.kind) {
            continue;
        }
        entries.push((id, entity));
    }
    entries.sort_by(|a, b| {
        (&a.1.kind, &a.1.name, &a.1.path, a.0).cmp(&(&b.1.kind, &b.1.name, &b.1.path, b.0))
    });
    let mut out = String::new();
    for (id, entity) in entries {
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
    let map = entity_map(store)?;
    let mut lines = Vec::new();
    for relation in store.relations_of(schema)? {
        let provenance = store
            .provenance_of(relation)
            .map(|value| value.to_string())
            .unwrap_or_else(|| "unknown".to_owned());
        let mut parts = Vec::new();
        for (role, object) in store.bindings_of(relation)? {
            parts.push(format!("{role}={}", entity_label(&map, object)));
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
    let map = entity_map(store)?;
    let mut entities: Vec<(ObjectId, IndexEntity)> =
        map.iter().map(|(id, e)| (*id, e.clone())).collect();
    entities.sort_by(|a, b| {
        (&a.1.kind, &a.1.name, &a.1.path, a.0).cmp(&(&b.1.kind, &b.1.name, &b.1.path, b.0))
    });
    let entities_json: Vec<Value> = entities
        .iter()
        .map(|(id, entity)| {
            json!({
                "id": id.as_raw(),
                "kind": entity.kind,
                "name": entity.name,
                "path": entity.path,
            })
        })
        .collect();

    let mut facts: Vec<(ObjectId, IndexFact)> = Vec::new();
    for id in store.objects_of_type(FACT) {
        facts.push((id, store.get::<IndexFact>(id)?.clone()));
    }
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
    for schema in RELATION_SCHEMAS {
        for relation in store.relations_of(schema)? {
            let provenance = store
                .provenance_of(relation)
                .map(|value| value.to_string())
                .unwrap_or_else(|| "unknown".to_owned());
            let mut bindings = Vec::new();
            let mut roles: BTreeMap<String, Vec<String>> = BTreeMap::new();
            let mut sort_bindings = Vec::new();
            for (role, object) in store.bindings_of(relation)? {
                let target = entity_label(&map, object);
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

pub fn check_drift(store: &BoundStore, expected: &Expected) -> AppResult<Vec<String>> {
    let mut drift = Vec::new();
    if store.store_id().as_bytes() != STORE_ID.as_bytes() {
        drift.push(format!("store_id differs from '{STORE_ID}'"));
    }
    let actual_schemas: BTreeSet<String> = store.schemas().map(str::to_owned).collect();
    let expected_schemas: BTreeSet<String> = RELATION_SCHEMAS
        .iter()
        .map(|schema| (*schema).to_owned())
        .collect();
    if actual_schemas != expected_schemas {
        drift.push(format!(
            "schema set differs: actual={actual_schemas:?} expected={expected_schemas:?}"
        ));
        if !expected_schemas.is_subset(&actual_schemas) {
            return Ok(drift);
        }
    }
    let existing = collect_existing(store)?;

    let mut actual_entities: BTreeMap<EntityKey, IndexEntity> = BTreeMap::new();
    for (key, records) in &existing.entities {
        if records.len() != 1 {
            drift.push(format!(
                "duplicate entity {}:{} count={}",
                key.0,
                key.1,
                records.len()
            ));
        }
        actual_entities.insert(key.clone(), records[0].1.clone());
    }
    for (key, entity) in &expected.entities {
        match actual_entities.get(key) {
            None => drift.push(format!("missing entity {}:{}", key.0, key.1)),
            Some(actual) if actual != entity => {
                drift.push(format!(
                    "entity payload differs for {}:{}: actual={:?} expected={:?}",
                    key.0, key.1, actual, entity
                ));
            }
            Some(_) => {}
        }
    }
    for key in actual_entities.keys() {
        if !expected.entities.contains_key(key) {
            drift.push(format!("unexpected entity {}:{}", key.0, key.1));
        }
    }

    let mut actual_facts: BTreeMap<(String, String), IndexFact> = BTreeMap::new();
    for (key, records) in &existing.facts {
        if records.len() != 1 {
            drift.push(format!(
                "duplicate fact {}:{} count={}",
                key.0,
                key.1,
                records.len()
            ));
        }
        actual_facts.insert(key.clone(), records[0].1.clone());
    }
    for (key, fact) in &expected.facts {
        match actual_facts.get(key) {
            None => drift.push(format!("missing fact {}:{}", key.0, key.1)),
            Some(actual) if actual != fact => {
                drift.push(format!(
                    "fact payload differs for {}:{}: actual={:?} expected={:?}",
                    key.0, key.1, actual, fact
                ));
            }
            Some(_) => {}
        }
    }
    for key in actual_facts.keys() {
        if !expected.facts.contains_key(key) {
            drift.push(format!("unexpected fact {}:{}", key.0, key.1));
        }
    }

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
                    match store.lineage_of(record.id) {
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
    for schema in RELATION_SCHEMAS {
        for relation in store.relations_of(schema)? {
            if store.provenance_of(relation) == Some(meros_core::Provenance::Derived) {
                count += 1;
            }
        }
    }
    Ok(count)
}
