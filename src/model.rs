//! L2 owned types, Codec registration, schemas and the transactional diff.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fs;
use std::io;
use std::path::Path;

use meros_core::{
    AlgebraicAnnotation, BoundStore, CodecError, CodecRegistry, DeriveTransactionExt, MerosError,
    Multiplicity, ObjectId, Provenance, RoleTarget, Store, StoreId,
};

pub const STORE_ID: &str = "meros-repo-index-v1";
pub const ENTITY: &str = "index.entity";
pub const FACT: &str = "index.fact";
pub const CONTAINS: &str = "index.contains";
pub const VALIDATES: &str = "index.validates";
pub const CHECKED_BY: &str = "index.checked_by";
pub const DEPENDS_ON: &str = "index.depends_on";
pub const RELATION_SCHEMAS: [&str; 4] = [CONTAINS, VALIDATES, CHECKED_BY, DEPENDS_ON];

pub type AppResult<T> = Result<T, Box<dyn Error>>;
pub type EntityKey = (String, String);
pub type FactKey = (String, String);

pub fn io_error(message: impl Into<String>) -> Box<dyn Error> {
    Box::new(io::Error::other(message.into()))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexEntity {
    pub kind: String,
    pub name: String,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexFact {
    pub subject: String,
    pub kind: String,
    pub value: String,
}

fn encode_parts(parts: [&str; 3]) -> Result<Vec<u8>, CodecError> {
    let mut out = Vec::new();
    for part in parts {
        let len = u32::try_from(part.len())
            .map_err(|_| CodecError::Payload("string exceeds u32 length".into()))?;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(part.as_bytes());
    }
    Ok(out)
}

fn decode_parts(bytes: &[u8]) -> Result<[String; 3], CodecError> {
    let mut pos = 0usize;
    let mut parts: [String; 3] = Default::default();
    for slot in &mut parts {
        let len_bytes = bytes
            .get(pos..pos + 4)
            .ok_or_else(|| CodecError::Payload("truncated string length".into()))?;
        let len = u32::from_le_bytes(len_bytes.try_into().expect("four-byte slice")) as usize;
        pos += 4;
        let end = pos
            .checked_add(len)
            .ok_or_else(|| CodecError::Payload("string length overflow".into()))?;
        let raw = bytes
            .get(pos..end)
            .ok_or_else(|| CodecError::Payload("truncated string body".into()))?;
        *slot = std::str::from_utf8(raw)
            .map_err(|_| CodecError::Payload("invalid string utf-8".into()))?
            .to_owned();
        pos = end;
    }
    if pos != bytes.len() {
        return Err(CodecError::Payload("trailing payload bytes".into()));
    }
    Ok(parts)
}

fn encode_entity(entity: &IndexEntity) -> Result<Vec<u8>, CodecError> {
    encode_parts([&entity.kind, &entity.name, &entity.path])
}

fn decode_entity(bytes: &[u8]) -> Result<IndexEntity, CodecError> {
    let [kind, name, path] = decode_parts(bytes)?;
    Ok(IndexEntity { kind, name, path })
}

fn encode_fact(fact: &IndexFact) -> Result<Vec<u8>, CodecError> {
    encode_parts([&fact.subject, &fact.kind, &fact.value])
}

fn decode_fact(bytes: &[u8]) -> Result<IndexFact, CodecError> {
    let [subject, kind, value] = decode_parts(bytes)?;
    Ok(IndexFact {
        subject,
        kind,
        value,
    })
}

pub fn build_registry() -> Result<CodecRegistry, CodecError> {
    let mut registry = CodecRegistry::new();
    registry.register_payload_codec::<IndexEntity, _, _>(
        ENTITY,
        1,
        encode_entity,
        decode_entity,
    )?;
    registry.register_payload_codec::<IndexFact, _, _>(FACT, 1, encode_fact, decode_fact)?;
    Ok(registry)
}

pub fn ensure_schema(store: &mut BoundStore) -> AppResult<()> {
    let existing: Vec<String> = store.schemas().map(str::to_owned).collect();
    if !existing.is_empty() {
        let actual: BTreeSet<String> = existing.into_iter().collect();
        let expected: BTreeSet<String> = RELATION_SCHEMAS.iter().map(|s| (*s).to_owned()).collect();
        if actual != expected {
            return Err(io_error(format!(
                "state has unexpected schema set: {actual:?} != {expected:?}"
            )));
        }
        return Ok(());
    }
    // Registration before the data transaction: type/schema declarations are
    // immutable once created and are preserved by CSR recovery.
    store.register_type::<IndexEntity>(ENTITY)?;
    store.register_type::<IndexFact>(FACT)?;
    let entity_target = RoleTarget::Data(ENTITY.into());
    store.register_schema(
        CONTAINS,
        [
            ("container", entity_target.clone(), Multiplicity::ExactlyOne),
            ("contained", entity_target.clone(), Multiplicity::ExactlyOne),
        ],
    )?;
    store.register_schema(
        VALIDATES,
        [
            ("test", entity_target.clone(), Multiplicity::ExactlyOne),
            ("spec", entity_target.clone(), Multiplicity::ExactlyOne),
        ],
    )?;
    store.register_schema(
        CHECKED_BY,
        [
            ("check", entity_target.clone(), Multiplicity::ExactlyOne),
            ("target", entity_target.clone(), Multiplicity::ExactlyOne),
        ],
    )?;
    store.register_schema(
        DEPENDS_ON,
        [
            ("dependent", entity_target.clone(), Multiplicity::ExactlyOne),
            ("dependency", entity_target, Multiplicity::ExactlyOne),
        ],
    )?;
    store.declare_algebra(
        DEPENDS_ON,
        AlgebraicAnnotation::Transitive {
            r_from: "dependent".into(),
            r_to: "dependency".into(),
        },
    )?;
    Ok(())
}

pub fn store_id() -> Result<StoreId, CodecError> {
    StoreId::new(STORE_ID)
}

pub fn load_state(path: &Path) -> AppResult<(BoundStore, CodecRegistry)> {
    let registry = build_registry()?;
    let bytes = fs::read(path)
        .map_err(|error| io_error(format!("cannot read state '{}': {error}", path.display())))?;
    let id = store_id()?;
    let store = BoundStore::recover(&bytes, &id, &registry)?;
    Ok((store, registry))
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> AppResult<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| io_error(format!("invalid output path '{}'", path.display())))?;
    let temp = path.with_file_name(format!("{name}.tmp.{}", std::process::id()));
    fs::write(&temp, bytes)?;
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(Box::new(error));
    }
    Ok(())
}

pub fn save_state(path: &Path, store: &BoundStore, registry: &CodecRegistry) -> AppResult<()> {
    let bytes = store.export(registry)?;
    write_atomic(path, &bytes)
}

// -- expected state and relation keys ---------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct RelKey {
    pub schema: String,
    pub bindings: Vec<(String, EntityKey)>,
}

impl RelKey {
    pub fn new(schema: &str, bindings: &[(String, EntityKey)]) -> Self {
        let mut bindings = bindings.to_vec();
        bindings.sort();
        Self {
            schema: schema.to_owned(),
            bindings,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpectedRelation {
    pub provenance: Provenance,
    pub bindings: Vec<(String, EntityKey)>,
}

#[derive(Default)]
pub struct Expected {
    pub entities: BTreeMap<EntityKey, IndexEntity>,
    pub facts: BTreeMap<FactKey, IndexFact>,
    pub direct: BTreeMap<RelKey, ExpectedRelation>,
}

impl Expected {
    pub fn add_entity(&mut self, kind: &str, name: &str, path: &str) -> AppResult<EntityKey> {
        let key = (kind.to_owned(), name.to_owned());
        let entity = IndexEntity {
            kind: key.0.clone(),
            name: key.1.clone(),
            path: path.to_owned(),
        };
        if let Some(previous) = self.entities.get(&key) {
            if previous != &entity {
                return Err(io_error(format!(
                    "conflicting entity payload for {}:{}",
                    kind, name
                )));
            }
        } else {
            self.entities.insert(key.clone(), entity);
        }
        Ok(key)
    }

    pub fn add_fact(&mut self, subject: &str, kind: &str, value: &str) -> AppResult<()> {
        let key = (subject.to_owned(), kind.to_owned());
        let fact = IndexFact {
            subject: key.0.clone(),
            kind: key.1.clone(),
            value: value.to_owned(),
        };
        if let Some(previous) = self.facts.get(&key) {
            if previous != &fact {
                return Err(io_error(format!(
                    "conflicting fact payload for {}:{}",
                    subject, kind
                )));
            }
        } else {
            self.facts.insert(key, fact);
        }
        Ok(())
    }

    pub fn add_relation(
        &mut self,
        schema: &str,
        bindings: &[(&str, EntityKey)],
        provenance: Provenance,
    ) -> AppResult<()> {
        if !RELATION_SCHEMAS.contains(&schema) {
            return Err(io_error(format!("unknown index schema '{schema}'")));
        }
        let bindings: Vec<(String, EntityKey)> = bindings
            .iter()
            .map(|(role, key)| ((*role).to_owned(), key.clone()))
            .collect();
        for (_, key) in &bindings {
            if !self.entities.contains_key(key) {
                return Err(io_error(format!(
                    "relation '{schema}' references missing entity {}:{}",
                    key.0, key.1
                )));
            }
        }
        let key = RelKey::new(schema, &bindings);
        if let Some(previous) = self.direct.get(&key) {
            if previous.provenance != provenance {
                return Err(io_error(format!(
                    "relation '{schema}' has conflicting provenance"
                )));
            }
            return Ok(());
        }
        self.direct.insert(
            key,
            ExpectedRelation {
                provenance,
                bindings,
            },
        );
        Ok(())
    }
}

pub fn transitive_rule() -> AlgebraicAnnotation {
    AlgebraicAnnotation::Transitive {
        r_from: "dependent".into(),
        r_to: "dependency".into(),
    }
}

pub fn expected_derived_keys(expected: &Expected) -> BTreeSet<RelKey> {
    let mut edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for key in expected.direct.keys().filter(|k| k.schema == DEPENDS_ON) {
        let mut dependent = None;
        let mut dependency = None;
        for (role, entity) in &key.bindings {
            if role == "dependent" {
                dependent = Some(entity.1.clone());
            } else if role == "dependency" {
                dependency = Some(entity.1.clone());
            }
        }
        if let (Some(from), Some(to)) = (dependent, dependency) {
            edges.entry(from).or_default().insert(to);
        }
    }
    let mut closure = BTreeSet::new();
    for start in edges.keys() {
        let mut seen = BTreeSet::new();
        let mut stack: Vec<String> = edges
            .get(start)
            .into_iter()
            .flat_map(|next| next.iter().cloned())
            .collect();
        while let Some(current) = stack.pop() {
            if !seen.insert(current.clone()) {
                continue;
            }
            if let Some(next) = edges.get(&current) {
                stack.extend(next.iter().cloned());
            }
        }
        for target in seen {
            let bindings = vec![
                (
                    "dependent".to_owned(),
                    ("package".to_owned(), start.clone()),
                ),
                (
                    "dependency".to_owned(),
                    ("package".to_owned(), target.clone()),
                ),
            ];
            let key = RelKey::new(DEPENDS_ON, &bindings);
            if !expected.direct.contains_key(&key) {
                closure.insert(key);
            }
        }
    }
    closure
}

// -- diff and transactional reconciliation ----------------------------------

#[derive(Clone)]
pub struct ExistingRelation {
    pub id: ObjectId,
    pub provenance: Provenance,
    pub object_ids: Vec<ObjectId>,
}

pub struct ExistingState {
    pub entities: BTreeMap<EntityKey, Vec<(ObjectId, IndexEntity)>>,
    pub facts: BTreeMap<FactKey, Vec<(ObjectId, IndexFact)>>,
    pub direct: BTreeMap<RelKey, Vec<ExistingRelation>>,
    pub derived: BTreeMap<RelKey, Vec<ExistingRelation>>,
}

pub fn collect_existing(store: &Store) -> Result<ExistingState, MerosError> {
    let mut state = ExistingState {
        entities: BTreeMap::new(),
        facts: BTreeMap::new(),
        direct: BTreeMap::new(),
        derived: BTreeMap::new(),
    };
    let mut id_to_key: BTreeMap<ObjectId, EntityKey> = BTreeMap::new();
    for id in store.objects_of_type(ENTITY) {
        let payload = store.get::<IndexEntity>(id)?.clone();
        let key = (payload.kind.clone(), payload.name.clone());
        id_to_key.insert(id, key.clone());
        state.entities.entry(key).or_default().push((id, payload));
    }
    for id in store.objects_of_type(FACT) {
        let payload = store.get::<IndexFact>(id)?.clone();
        let key = (payload.subject.clone(), payload.kind.clone());
        state.facts.entry(key).or_default().push((id, payload));
    }
    for schema in RELATION_SCHEMAS {
        for id in store.relations_of(schema)? {
            let provenance = store.provenance_of(id).ok_or(MerosError::NotFound(id))?;
            let mut bindings = Vec::new();
            let mut object_ids = Vec::new();
            for (role, object) in store.bindings_of(id)? {
                let key = id_to_key
                    .get(&object)
                    .cloned()
                    .ok_or(MerosError::NotFound(object))?;
                bindings.push((role.to_owned(), key));
                object_ids.push(object);
            }
            let key = RelKey::new(schema, &bindings);
            let record = ExistingRelation {
                id,
                provenance,
                object_ids,
            };
            if provenance == Provenance::Derived {
                state.derived.entry(key).or_default().push(record);
            } else {
                state.direct.entry(key).or_default().push(record);
            }
        }
    }
    Ok(state)
}

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct UpdateStats {
    pub inserted_entities: usize,
    pub updated_entities: usize,
    pub removed_entities: usize,
    pub inserted_facts: usize,
    pub updated_facts: usize,
    pub removed_facts: usize,
    pub inserted_relations: usize,
    pub removed_relations: usize,
    pub derived_relations: usize,
}

impl UpdateStats {
    pub fn changed(&self) -> bool {
        self.inserted_entities
            + self.updated_entities
            + self.removed_entities
            + self.inserted_facts
            + self.updated_facts
            + self.removed_facts
            + self.inserted_relations
            + self.removed_relations
            + self.derived_relations
            > 0
    }
}

pub fn apply_expected(store: &mut BoundStore, expected: &Expected) -> AppResult<UpdateStats> {
    for (key, relation) in &expected.direct {
        for (_, entity) in &relation.bindings {
            if !expected.entities.contains_key(entity) {
                return Err(io_error(format!(
                    "relation '{}' references missing entity {}:{}",
                    key.schema, entity.0, entity.1
                )));
            }
        }
    }
    let expected_derived = expected_derived_keys(expected);
    let stats = store.transaction(|txn| -> Result<UpdateStats, MerosError> {
        let existing = collect_existing(txn)?;
        let mut stats = UpdateStats::default();

        let mut kept_entities: BTreeMap<EntityKey, (ObjectId, IndexEntity)> = BTreeMap::new();
        let mut removed_entity_ids: BTreeSet<ObjectId> = BTreeSet::new();
        for (key, records) in &existing.entities {
            if expected.entities.contains_key(key) {
                let (id, payload) = records[0].clone();
                kept_entities.insert(key.clone(), (id, payload));
                removed_entity_ids.extend(records.iter().skip(1).map(|(id, _)| *id));
            } else {
                removed_entity_ids.extend(records.iter().map(|(id, _)| *id));
            }
        }

        let mut kept_facts: BTreeMap<FactKey, (ObjectId, IndexFact)> = BTreeMap::new();
        let mut removed_fact_ids: BTreeSet<ObjectId> = BTreeSet::new();
        for (key, records) in &existing.facts {
            if expected.facts.contains_key(key) {
                let (id, payload) = records[0].clone();
                kept_facts.insert(key.clone(), (id, payload));
                removed_fact_ids.extend(records.iter().skip(1).map(|(id, _)| *id));
            } else {
                removed_fact_ids.extend(records.iter().map(|(id, _)| *id));
            }
        }

        let mut relations_to_remove: BTreeSet<ObjectId> = BTreeSet::new();
        let mut kept_direct_keys: BTreeSet<RelKey> = BTreeSet::new();
        for (key, records) in &existing.direct {
            let expected_provenance = expected.direct.get(key).map(|rel| rel.provenance);
            let mut kept_one = false;
            for record in records {
                let binds_removed = record
                    .object_ids
                    .iter()
                    .any(|id| removed_entity_ids.contains(id));
                let valid = expected_provenance == Some(record.provenance) && !binds_removed;
                if valid && !kept_one {
                    kept_one = true;
                    kept_direct_keys.insert(key.clone());
                } else {
                    relations_to_remove.insert(record.id);
                }
            }
        }
        let depends_direct_changed = existing.direct.iter().any(|(key, records)| {
            key.schema == DEPENDS_ON
                && records
                    .iter()
                    .any(|record| relations_to_remove.contains(&record.id))
        }) || expected
            .direct
            .keys()
            .any(|key| key.schema == DEPENDS_ON && !kept_direct_keys.contains(key));

        let derived_matches = existing.derived.len() == expected_derived.len()
            && expected_derived.iter().all(|key| {
                existing
                    .derived
                    .get(key)
                    .is_some_and(|records| records.len() == 1)
            });
        let rebuild_derived = depends_direct_changed || !derived_matches;
        if rebuild_derived {
            for records in existing.derived.values() {
                relations_to_remove.extend(records.iter().map(|record| record.id));
            }
        }

        for id in &relations_to_remove {
            txn.remove(*id)?;
            stats.removed_relations += 1;
        }
        for id in &removed_entity_ids {
            txn.remove(*id)?;
            stats.removed_entities += 1;
        }
        for id in &removed_fact_ids {
            txn.remove(*id)?;
            stats.removed_facts += 1;
        }

        let mut entity_ids: BTreeMap<EntityKey, ObjectId> = kept_entities
            .iter()
            .map(|(key, (id, _))| (key.clone(), *id))
            .collect();
        for (key, entity) in &expected.entities {
            if let Some((id, previous)) = kept_entities.get(key) {
                if previous != entity {
                    txn.update_payload(*id, entity.clone(), Provenance::Observed)?;
                    stats.updated_entities += 1;
                }
            } else {
                let id = txn.insert(entity.clone(), Provenance::Observed)?;
                entity_ids.insert(key.clone(), id);
                stats.inserted_entities += 1;
            }
        }

        for (key, fact) in &expected.facts {
            if let Some((id, previous)) = kept_facts.get(key) {
                if previous != fact {
                    txn.update_payload(*id, fact.clone(), Provenance::Observed)?;
                    stats.updated_facts += 1;
                }
            } else {
                txn.insert(fact.clone(), Provenance::Observed)?;
                stats.inserted_facts += 1;
            }
        }

        for (key, relation) in &expected.direct {
            if kept_direct_keys.contains(key) {
                continue;
            }
            let mut bindings: Vec<(&str, ObjectId)> = Vec::with_capacity(relation.bindings.len());
            for (role, entity_key) in &relation.bindings {
                let Some(id) = entity_ids.get(entity_key).copied() else {
                    return Err(MerosError::NotFound(
                        ObjectId::from_raw(1).expect("one is a valid object id"),
                    ));
                };
                bindings.push((role.as_str(), id));
            }
            txn.insert_relation(&key.schema, &bindings, relation.provenance)?;
            stats.inserted_relations += 1;
        }

        if rebuild_derived {
            stats.derived_relations = txn.derive()?;
        }
        Ok(stats)
    })?;
    Ok(stats)
}
