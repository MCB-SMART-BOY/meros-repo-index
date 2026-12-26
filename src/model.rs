//! Repository objects, their CSR codecs and transactional reconciliation.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::sync::LazyLock;

use meros::relations::Edge;
use meros::{
    AlgebraicAnnotation, BoundStore, CodecError, DeriveTransactionExt, Links, MerosError, Model,
    ObjectId, ObjectMap, ObjectRead, Objects, Provenance, Store, StoreId, Transaction, commit, put,
};

pub const STORE_ID: &str = "meros-repo-index-v1";
pub const ENTITY: Objects<IndexEntity> = Objects::new("index.entity");
pub const FACT: Objects<IndexFact> = Objects::new("index.fact");
pub const CONTAINS: Links<'static> = Links::new("index.contains", "container", "contained");
pub const VALIDATES: Links<'static> = Links::new("index.validates", "test", "spec");
pub const CHECKED_BY: Links<'static> = Links::new("index.checked_by", "check", "target");
pub const DEPENDS_ON: Links<'static> = Links::new("index.depends_on", "dependent", "dependency");

// Keep registration order stable so newly created CSR files retain the same schema IDs.
pub const RELATIONS: [Links<'static>; 4] = [CONTAINS, VALIDATES, CHECKED_BY, DEPENDS_ON];

pub fn relation_schemas() -> [&'static str; 4] {
    RELATIONS.map(Links::schema)
}

pub type AppResult<T> = Result<T, Box<dyn Error>>;
pub type BusinessKey = (String, String);
pub type EntityKey = BusinessKey;
pub type FactKey = BusinessKey;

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

impl IndexEntity {
    pub fn key(&self) -> EntityKey {
        (self.kind.clone(), self.name.clone())
    }
}

impl IndexFact {
    fn key(&self) -> FactKey {
        (self.subject.clone(), self.kind.clone())
    }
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

// One immutable model for every fresh, recovered and merged Store.
// Keep v1 declaration order and annotate only package dependencies.
pub fn index_model() -> &'static Model<BoundStore> {
    static MODEL: LazyLock<Model<BoundStore>> = LazyLock::new(|| {
        let mut model = Model::new()
            .codec(ENTITY, 1, encode_entity, decode_entity)
            .expect("valid static entity codec")
            .codec(FACT, 1, encode_fact, decode_fact)
            .expect("valid static fact codec");
        for links in RELATIONS {
            model = if links.schema() == DEPENDS_ON.schema() {
                model.transitive(links, ENTITY.role(), ENTITY.role())
            } else {
                model.links(links, ENTITY.role(), ENTITY.role())
            };
        }
        model
    });
    &MODEL
}

pub fn index_edges(store: &Store, links: Links<'_>) -> AppResult<Vec<Edge>> {
    index_model().validate_link(store, links)?;
    Ok(links.strict_edges(store)?)
}

// Extra schemas remain queryable. A writer cannot safely reconcile them.
fn require_index_schema(store: &Store) -> AppResult<()> {
    let actual: BTreeSet<_> = store.schemas().collect();
    let expected = BTreeSet::from(relation_schemas());
    if actual != expected {
        return Err(io_error(format!(
            "state has unexpected schema set: {actual:?} != {expected:?}"
        )));
    }
    Ok(())
}

pub fn store_id() -> Result<StoreId, CodecError> {
    StoreId::new(STORE_ID)
}

pub fn new_state() -> AppResult<BoundStore> {
    Ok(index_model().bound(store_id()?)?)
}

pub fn load_state(path: &Path) -> AppResult<BoundStore> {
    let bytes = fs::read(path)
        .map_err(|error| io_error(format!("cannot read state '{}': {error}", path.display())))?;
    Ok(index_model().recover(&bytes, &store_id()?)?)
}

enum Publish {
    Replace,
    Create,
}

// Only unlink a staging file we created. Neither a stale sibling nor a failed
// write must affect an existing index. Merge must never replace its destination.
fn publish(path: &Path, bytes: &[u8], mode: Publish) -> AppResult<()> {
    let mut name = path
        .file_name()
        .ok_or_else(|| io_error(format!("invalid output path '{}'", path.display())))?
        .to_os_string();
    let pid = std::process::id();
    name.push(match mode {
        Publish::Replace => format!(".tmp.{pid}"),
        Publish::Create => format!(".merge.{pid}.tmp"),
    });
    let temp = path.with_file_name(name);
    let mut file = fs::File::create_new(&temp)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let result = written.and_then(|()| match mode {
        Publish::Replace => fs::rename(&temp, path),
        Publish::Create => fs::hard_link(&temp, path),
    });
    if result.is_err() || matches!(mode, Publish::Create) {
        let _ = fs::remove_file(&temp);
    }
    result.map_err(|error| io_error(format!("cannot publish '{}': {error}", path.display())))
}

// A path like missing/../state.csr may only resolve after mkdir. Never
// mistake a dangling symlink or an inaccessible file for a new destination.
pub fn prepare_output(path: &Path) -> io::Result<bool> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn same_file(state: &Path, out: &Path) -> io::Result<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let a = fs::metadata(state)?;
        let b = fs::metadata(out)?;
        Ok((a.dev(), a.ino()) == (b.dev(), b.ino()))
    }
    #[cfg(not(unix))]
    {
        Ok(state.canonicalize()? == out.canonicalize()?)
    }
}

pub fn write_json(state: &Path, out: &Path, bytes: &[u8]) -> AppResult<()> {
    if prepare_output(out)? && same_file(state, out)? {
        return Err(io_error("JSON output must differ from the input state"));
    }
    publish(out, bytes, Publish::Replace)
}

pub fn save_state(path: &Path, store: &BoundStore) -> AppResult<()> {
    let bytes = index_model().export(store)?;
    publish(path, &bytes, Publish::Replace)
}

// -- expected state and relation keys ---------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct RelKey {
    pub schema: &'static str,
    pub bindings: [(&'static str, EntityKey); 2],
}

impl RelKey {
    pub fn new(links: Links<'static>, source: EntityKey, target: EntityKey) -> Self {
        // The v1 index allocates relation IDs in lexical role order.
        let mut bindings = links.bindings(source, target);
        bindings.sort();
        Self {
            schema: links.schema(),
            bindings,
        }
    }

    // The CSR bindings themselves retain source-to-target order.
    fn endpoints(&self, links: Links<'_>) -> (&EntityKey, &EntityKey) {
        let [(first_role, first), (_, second)] = &self.bindings;
        if *first_role == links.source_role() {
            (first, second)
        } else {
            (second, first)
        }
    }
}

pub struct ExpectedRelation {
    pub provenance: Provenance,
    pub links: Links<'static>,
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
        links: Links<'static>,
        source: &EntityKey,
        target: &EntityKey,
        provenance: Provenance,
    ) -> AppResult<()> {
        let schema = links.schema();
        if !relation_schemas().contains(&schema) {
            return Err(io_error(format!("unknown index schema '{schema}'")));
        }
        for key in [source, target] {
            if !self.entities.contains_key(key) {
                return Err(io_error(format!(
                    "relation '{schema}' references missing entity {}:{}",
                    key.0, key.1
                )));
            }
        }
        let key = RelKey::new(links, source.clone(), target.clone());
        if let Some(previous) = self.direct.get(&key) {
            if previous.provenance != provenance {
                return Err(io_error(format!(
                    "relation '{schema}' from {}:{} to {}:{} has conflicting provenance",
                    source.0, source.1, target.0, target.1
                )));
            }
            return Ok(());
        }
        self.direct
            .insert(key, ExpectedRelation { provenance, links });
        Ok(())
    }
}

// Combine observations of the same workspace. Resolve IDs in each source
// independently, including when the two files share the same v1 StoreId.
fn include_observations(expected: &mut Expected, store: &Store) -> AppResult<()> {
    let existing = collect_existing(store)?;
    // Within one source an ambiguous key cannot be resolved by union. Update
    // can repair it against the original checkout, preserving the first ID.
    let unique = |ids: Vec<ObjectId>| match ids.as_slice() {
        [id] => Ok(*id),
        _ => Err(io_error(format!("objects {ids:?} share a business key"))),
    };
    for ids in existing.entities.into_values() {
        let entity = store.get::<IndexEntity>(unique(ids)?)?;
        expected.add_entity(&entity.kind, &entity.name, &entity.path)?;
    }
    for ids in existing.facts.into_values() {
        let fact = store.get::<IndexFact>(unique(ids)?)?;
        expected.add_fact(&fact.subject, &fact.kind, &fact.value)?;
    }
    for (key, records) in existing.direct {
        let links = RELATIONS
            .into_iter()
            .find(|links| links.schema() == key.schema)
            .expect("collected relation has an index declaration");
        let (source, target) = key.endpoints(links);
        for record in records {
            expected.add_relation(links, source, target, record.provenance)?;
        }
    }
    // Historical lineage may refer to removed inputs. Only direct evidence
    // contributes to a union, whose transitive closure is always recomputed.
    for (key, records) in existing.derived {
        if key.schema != DEPENDS_ON.schema()
            || records
                .iter()
                .any(|record| store.lineage_of(record.edge.relation).is_none())
        {
            return Err(io_error("invalid derived dependency in source"));
        }
    }
    Ok(())
}

pub fn merge_states(left: &Path, right: &Path, out: &Path) -> AppResult<()> {
    let mut expected = Expected::default();
    for path in [left, right] {
        let source = load_state(path)?;
        include_observations(&mut expected, &source)
            .map_err(|error| io_error(format!("cannot merge '{}': {error}", path.display())))?;
    }
    let mut merged = new_state()?;
    apply_expected(&mut merged, &expected)?;
    let bytes = index_model().export(&merged)?;
    publish(out, &bytes, Publish::Create)
}

pub fn transitive_rule() -> AlgebraicAnnotation {
    AlgebraicAnnotation::Transitive {
        r_from: DEPENDS_ON.source_role().into(),
        r_to: DEPENDS_ON.target_role().into(),
    }
}

pub fn expected_derived_keys(expected: &Expected) -> BTreeSet<RelKey> {
    let mut edges: BTreeMap<&EntityKey, Vec<&EntityKey>> = BTreeMap::new();
    for key in expected
        .direct
        .keys()
        .filter(|k| k.schema == DEPENDS_ON.schema())
    {
        let (dependent, dependency) = key.endpoints(DEPENDS_ON);
        edges.entry(dependent).or_default().push(dependency);
    }
    let mut closure = BTreeSet::new();
    for (&start, next) in &edges {
        let mut seen = BTreeSet::new();
        let mut stack = next.clone();
        while let Some(current) = stack.pop() {
            if seen.insert(current)
                && let Some(next) = edges.get(current)
            {
                stack.extend(next);
            }
        }
        for target in seen {
            let key = RelKey::new(DEPENDS_ON, start.clone(), target.clone());
            if !expected.direct.contains_key(&key) {
                closure.insert(key);
            }
        }
    }
    closure
}

// -- diff and transactional reconciliation ----------------------------------

// A recovered snapshot can contain duplicate keys. Keep all IDs in store order
// until check reports them or update chooses the first survivor.
pub type RecordIds = BTreeMap<BusinessKey, Vec<ObjectId>>;

pub struct ExistingRelation {
    pub edge: Edge,
    pub provenance: Provenance,
}

impl ExistingRelation {
    pub fn has_live_lineage(&self, store: &Store) -> bool {
        store.lineage_of(self.edge.relation).is_some_and(|lineage| {
            lineage.rule() == &transitive_rule()
                && lineage.inputs().len() == 2
                && lineage.inputs().iter().all(|&id| store.exists(id))
                && lineage.produced_at().as_u64() <= store.revision().as_u64()
        })
    }

    fn binds_any(&self, removed: &BTreeSet<ObjectId>) -> bool {
        removed.contains(&self.edge.source) || removed.contains(&self.edge.target)
    }
}

#[derive(Default)]
pub struct ExistingState {
    pub entities: RecordIds,
    pub facts: RecordIds,
    pub direct: BTreeMap<RelKey, Vec<ExistingRelation>>,
    pub derived: BTreeMap<RelKey, Vec<ExistingRelation>>,
}

pub fn collect_existing(store: &Store) -> AppResult<ExistingState> {
    require_index_schema(store)?;
    if store.object_ids().into_iter().any(|id| store.is_scope(id)) {
        return Err(io_error("unsupported repository index containing scopes"));
    }
    let mut state = ExistingState::default();
    for row in ENTITY.iter(store) {
        let (id, entity) = row?;
        if store.provenance_of(id) != Some(Provenance::Observed) {
            return Err(io_error(format!(
                "unobserved entity {}:{}",
                entity.kind, entity.name
            )));
        }
        state.entities.entry(entity.key()).or_default().push(id);
    }
    for row in FACT.iter(store) {
        let (id, fact) = row?;
        if store.provenance_of(id) != Some(Provenance::Observed) {
            return Err(io_error(format!(
                "unobserved fact {}:{}",
                fact.subject, fact.kind
            )));
        }
        let key = fact.key();
        state.facts.entry(key).or_default().push(id);
    }
    for links in RELATIONS {
        for edge in index_edges(store, links)? {
            let id = edge.relation;
            let provenance = store.provenance_of(id).ok_or(MerosError::NotFound(id))?;
            let key = RelKey::new(
                links,
                store.get::<IndexEntity>(edge.source)?.key(),
                store.get::<IndexEntity>(edge.target)?.key(),
            );
            let records = if provenance == Provenance::Derived {
                &mut state.derived
            } else {
                &mut state.direct
            };
            records
                .entry(key)
                .or_default()
                .push(ExistingRelation { edge, provenance });
        }
    }
    Ok(state)
}

fn removed_ids<T>(existing: &RecordIds, expected: &BTreeMap<BusinessKey, T>) -> BTreeSet<ObjectId> {
    let mut removed = BTreeSet::new();
    for (key, ids) in existing {
        // Only the first ID survives, and only when the key still exists.
        let keep = usize::from(expected.contains_key(key));
        removed.extend(ids.iter().skip(keep));
    }
    removed
}

fn put_if_changed<T: Clone + Eq + Send + Sync + 'static>(
    tx: &mut Transaction<'_>,
    id: Option<ObjectId>,
    value: &T,
    inserted: &mut usize,
    updated: &mut usize,
) -> Result<ObjectId, MerosError> {
    if let Some(id) = id {
        if tx.get::<T>(id)? == value {
            return Ok(id);
        }
        *updated += 1;
    } else {
        *inserted += 1;
    }
    put(tx, id, value.clone(), Provenance::Observed)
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
        self != &Self::default()
    }
}

pub fn apply_expected(store: &mut BoundStore, expected: &Expected) -> AppResult<UpdateStats> {
    let expected_derived = expected_derived_keys(expected);
    let result = commit(store, |txn| -> AppResult<UpdateStats> {
        let existing = collect_existing(txn)?;
        let removed_entity_ids = removed_ids(&existing.entities, &expected.entities);
        let removed_fact_ids = removed_ids(&existing.facts, &expected.facts);
        let mut relations_to_remove = BTreeSet::new();
        let mut kept_direct_keys = BTreeSet::new();
        let mut removed_dependency = false;
        for (key, records) in &existing.direct {
            let expected_provenance = expected.direct.get(key).map(|rel| rel.provenance);
            for record in records {
                if expected_provenance == Some(record.provenance)
                    && !record.binds_any(&removed_entity_ids)
                    && kept_direct_keys.insert(key)
                {
                    continue;
                }
                relations_to_remove.insert(record.edge.relation);
                removed_dependency |= key.schema == DEPENDS_ON.schema();
            }
        }
        let added_dependency = expected
            .direct
            .keys()
            .any(|key| key.schema == DEPENDS_ON.schema() && !kept_direct_keys.contains(key));
        let derived_matches = existing.derived.len() == expected_derived.len()
            && expected_derived.iter().all(|key| {
                existing.derived.get(key).is_some_and(|records| {
                    records.len() == 1
                        && !records[0].binds_any(&removed_entity_ids)
                        && records[0].has_live_lineage(txn)
                })
            });
        let rebuild_derived = removed_dependency || added_dependency || !derived_matches;
        if rebuild_derived {
            for records in existing.derived.values() {
                relations_to_remove.extend(records.iter().map(|record| record.edge.relation));
            }
        }

        let mut stats = UpdateStats {
            removed_relations: relations_to_remove.len(),
            removed_entities: removed_entity_ids.len(),
            removed_facts: removed_fact_ids.len(),
            ..UpdateStats::default()
        };
        // Release all referring links before deleting any of their endpoints.
        for id in relations_to_remove
            .into_iter()
            .chain(removed_entity_ids)
            .chain(removed_fact_ids)
        {
            txn.remove(id)?;
        }

        let mut entity_ids = ObjectMap::new();
        for (key, entity) in &expected.entities {
            let id = put_if_changed(
                txn,
                existing.entities.get(key).map(|ids| ids[0]),
                entity,
                &mut stats.inserted_entities,
                &mut stats.updated_entities,
            )?;
            entity_ids.bind(key, id)?;
        }

        for (key, fact) in &expected.facts {
            put_if_changed(
                txn,
                existing.facts.get(key).map(|ids| ids[0]),
                fact,
                &mut stats.inserted_facts,
                &mut stats.updated_facts,
            )?;
        }

        for (key, relation) in &expected.direct {
            if kept_direct_keys.contains(key) {
                continue;
            }
            let resolve = |entity: &EntityKey| {
                entity_ids.id(entity).ok_or_else(|| {
                    io_error(format!(
                        "relation '{}' references missing entity {}:{}",
                        key.schema, entity.0, entity.1
                    ))
                })
            };
            let (source, target) = key.endpoints(relation.links);
            relation.links.insert_in(
                txn,
                resolve(source)?,
                resolve(target)?,
                relation.provenance,
            )?;
            stats.inserted_relations += 1;
        }

        if rebuild_derived {
            stats.derived_relations = txn.derive()?;
        }
        Ok(stats)
    })?;
    Ok(result.value)
}
