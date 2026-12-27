//! Failures keep their original source. Paths, keys and parser output never
//! cross the CLI boundary. A staging cleanup failure cannot change the result.

use std::{error::Error, io, process::ExitStatus};

use meros::{
    BindError, CodecError, MerosError, ModelError, ObjectId, SchemaMismatch, StrictEdgeError,
};

use crate::model::{BusinessKey, RelKey};

pub type AppResult<T> = Result<T, Failure>;

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum Role {
    State,
    Left,
    Right,
    Repo,
    Out,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Reason {
    Usage(&'static str),
    StateMissing,
    StateRead,
    StateTruncated,
    StateVersion,
    StateIdentity,
    StateInvalid,
    Schema,
    Declaration(SchemaMismatch),
    Scope,
    UnobservedEntity,
    UnobservedFact,
    DuplicateEntity,
    DuplicateFact,
    InvalidLineage,
    EntityConflict(BusinessKey),
    FactConflict(BusinessKey),
    ProvenanceConflict(Box<RelKey>),
    MissingEntity {
        schema: &'static str,
        key: BusinessKey,
    },
    UnknownSchema,
    StrictEdge(Option<ObjectId>),
    Store,
    Repository,
    OutsideRepository,
    Cargo(ExitStatus),
    Metadata,
    Git(ExitStatus),
    GitPath,
    TaskRegistry,
    TaskArguments,
    Spec,
    TestSource,
    Encode,
    OutputAlias,
    OutputExists,
    StageOutput,
    Publish,
    Stdout,
}

#[derive(Debug)]
pub struct Failure {
    pub reason: Reason,
    pub role: Option<Role>,
    source: Option<Box<dyn Error>>,
    pub cleanup: Option<io::Error>,
}

impl From<Reason> for Failure {
    fn from(reason: Reason) -> Self {
        Self {
            reason,
            role: None,
            source: None,
            cleanup: None,
        }
    }
}

impl Reason {
    pub fn caused_by(self, source: impl Error + 'static) -> Failure {
        Failure {
            source: Some(Box::new(source)),
            ..self.into()
        }
    }
}

impl Failure {
    pub fn at(mut self, role: Role) -> Self {
        self.role = Some(role);
        self
    }

    pub fn recover(source: ModelError) -> Self {
        let reason = match &source {
            ModelError::Codec(CodecError::Truncated) => Reason::StateTruncated,
            ModelError::Codec(
                CodecError::UnsupportedFormatVersion(_)
                | CodecError::UnsupportedPayloadVersion { .. },
            ) => Reason::StateVersion,
            ModelError::Codec(CodecError::StoreIdMismatch { .. }) => Reason::StateIdentity,
            ModelError::Schema { reason, .. } => Reason::Declaration(*reason),
            ModelError::Store(MerosError::UnknownRole { .. } | MerosError::SchemaNotFound(_)) => {
                Reason::Schema
            }
            _ => Reason::StateInvalid,
        };
        reason.caused_by(source)
    }
}

impl Error for Failure {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.source.as_deref()
    }
}

impl From<MerosError> for Failure {
    fn from(source: MerosError) -> Self {
        Reason::Store.caused_by(source)
    }
}

impl From<ModelError> for Failure {
    fn from(source: ModelError) -> Self {
        Reason::Store.caused_by(source)
    }
}

impl From<StrictEdgeError> for Failure {
    fn from(source: StrictEdgeError) -> Self {
        Reason::StrictEdge(source.relation).caused_by(source)
    }
}

impl From<BindError> for Failure {
    fn from(source: BindError) -> Self {
        Reason::Store.caused_by(source)
    }
}

// Unqualified filesystem reads are part of repository discovery. Snapshot
// reads, staging and publication carry their own context at the call site.
impl From<io::Error> for Failure {
    fn from(source: io::Error) -> Self {
        Reason::Repository.caused_by(source)
    }
}
