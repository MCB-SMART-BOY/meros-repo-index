//! Only fixed labels and counts pass from domain errors to the public CLI.
use std::fmt;
use std::io::Write;
use std::process::ExitCode;

use meros::SchemaMismatch;
use serde_json::json;

use crate::error::{AppResult, Failure, Reason, Role};
use crate::model::Published;
use crate::query::{Drift, Record};

pub enum Report {
    Data(String),
    Saved(String, Published),
    Different(Vec<Drift>),
}

impl Role {
    fn name(self) -> &'static str {
        match self {
            Self::State => "state",
            Self::Left => "left",
            Self::Right => "right",
            Self::Repo => "repo",
            Self::Out => "out",
        }
    }
}

impl Reason {
    fn description(&self) -> (&'static str, &'static str) {
        use Reason::*;
        match self {
            Usage(hint) => ("usage", hint),
            StateMissing => ("state_missing", "snapshot not found"),
            StateRead => ("state_read", "cannot read snapshot"),
            StateTruncated => (
                "state_truncated",
                "truncated snapshot. Restore a backup or rebuild under a new name",
            ),
            StateVersion => ("state_version", "unsupported snapshot version"),
            StateIdentity => ("state_identity", "snapshot belongs to another store"),
            StateInvalid => (
                "state_invalid",
                "invalid snapshot. Keep the original and check a backup",
            ),
            Schema => ("schema_mismatch", "incompatible index declarations"),
            Declaration(mismatch) => match mismatch {
                SchemaMismatch::Roles => ("schema_roles", "expected two distinct relation roles"),
                SchemaMismatch::Target { .. } => ("schema_target", "incompatible role target"),
                SchemaMismatch::Multiplicity { .. } => (
                    "schema_multiplicity",
                    "expected exactly one binding for the role",
                ),
                SchemaMismatch::Algebra => ("schema_algebra", "incompatible relation algebra"),
                SchemaMismatch::Direction => {
                    ("schema_direction", "incompatible relation direction")
                }
            },
            Scope => ("unsupported_scope", "cannot reconcile scopes"),
            UnobservedEntity => ("unobserved_entity", "entity is not observed"),
            UnobservedFact => ("unobserved_fact", "fact is not observed"),
            DuplicateEntity => ("duplicate_entity", "multiple entities share a key"),
            DuplicateFact => ("duplicate_fact", "multiple facts share a key"),
            InvalidLineage => ("invalid_lineage", "invalid derivation in snapshot"),
            EntityConflict(_) => (
                "entity_conflict",
                "conflicting entity paths. Check both sources",
            ),
            FactConflict(_) => ("fact_conflict", "conflicting facts. Check source versions"),
            ProvenanceConflict(_) => ("provenance_conflict", "conflicting relation provenance"),
            MissingEntity { .. } => ("missing_entity", "a relation has a missing endpoint"),
            StrictEdge(Some(_)) => ("invalid_relation", "cannot import a relation"),
            StrictEdge(None) => ("relation_scan", "cannot start a relation scan"),
            UnknownSchema => ("unknown_schema", "unknown relation schema"),
            Store => ("store", "index operation failed"),
            Repository => (
                "repository",
                "cannot read repository. Check the directory and Cargo.toml",
            ),
            OutsideRepository => (
                "outside_repository",
                "an indexed path is outside the repository",
            ),
            Cargo(_) | Metadata => ("cargo_metadata", "cannot obtain valid Cargo metadata"),
            Git(_) | GitPath => ("git_files", "cannot list Git files"),
            TaskRegistry => ("task_registry", "cannot load the task registry"),
            TaskArguments => (
                "task_arguments",
                "expected task argv with a nonempty program and string arguments",
            ),
            Spec => ("spec", "cannot read a specification"),
            TestSource => ("test_source", "cannot read a test source"),
            Encode => ("encode", "cannot encode the result"),
            OutputAlias => ("output_alias", "export would overwrite the input snapshot"),
            OutputExists => (
                "output_exists",
                "destination already exists. Choose a new file",
            ),
            StageOutput => (
                "stage_output",
                "cannot stage output. Check the destination directory",
            ),
            Publish => (
                "publish",
                "publication not confirmed. Verify the destination before writing again",
            ),
            Stdout => ("stdout", "cannot write standard output"),
        }
    }

    fn handling(&self, role: Option<Role>) -> (&'static str, &'static str) {
        use Reason::*;
        match self {
            Usage(_) => ("arguments", "check_arguments"),
            StateMissing | StateRead => ("read", "check_input"),
            StateVersion => ("recover", "check_version"),
            StateIdentity => ("recover", "check_input"),
            StateTruncated | StateInvalid => ("recover", "restore_or_rebuild"),
            Declaration(_) | Schema | Scope | UnobservedEntity | UnobservedFact
            | InvalidLineage => ("validate", "check_snapshot"),
            DuplicateEntity | DuplicateFact => ("merge", "repair_copy"),
            EntityConflict(_) | FactConflict(_) | ProvenanceConflict(_) => {
                if role == Some(Role::Repo) {
                    ("scan", "check_repository")
                } else {
                    ("merge", "compare_inputs")
                }
            }
            MissingEntity { .. } | Store => ("index", "inspect_index"),
            StrictEdge(_) => ("read_relations", "check_snapshot"),
            UnknownSchema => ("query", "check_schema"),
            Repository | OutsideRepository | Cargo(_) | Metadata | Git(_) | GitPath
            | TaskRegistry | TaskArguments | Spec | TestSource => ("scan", "check_repository"),
            Encode => ("encode", "inspect_index"),
            OutputAlias => ("prepare", "choose_new_output"),
            OutputExists => ("publish", "choose_new_output"),
            StageOutput => ("stage", "check_destination"),
            Publish => ("publish", "verify_output"),
            Stdout => ("stdout", "check_output"),
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(role) = self.role {
            write!(f, "{}: ", role.name())?;
        }
        f.write_str(self.reason.description().1)
    }
}

impl fmt::Display for Record {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Entity(_) => "entity",
            Self::Fact(_) => "fact",
            Self::Relation(_) => "relation",
            Self::Derived(_) => "derived relation",
        })
    }
}

impl fmt::Display for Drift {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(record) => write!(f, "missing {record}"),
            Self::Duplicate(record, n) => write!(f, "duplicate {record} count={n}"),
            Self::Changed(record) => write!(f, "{record} payload differs"),
            Self::Unexpected(record) => write!(f, "unexpected {record}"),
            Self::Provenance(_) => f.write_str("relation provenance differs"),
            Self::Lineage(_) => f.write_str("derived relation has invalid or missing lineage"),
            Self::Revision => f.write_str("zero revision for non-empty index"),
        }
    }
}

pub struct Cli {
    pub json: bool,
    pub operation: &'static str,
    pub query: Option<&'static str>,
}

impl Cli {
    fn failure(&self, error: &Failure, saved: Option<&Published>) -> String {
        if !self.json {
            let mut text = match self.query {
                Some(kind) => format!("error: query {kind}: {error}"),
                None => format!("error: {}: {error}", self.operation),
            };
            if saved.is_some_and(|p| p.changed == Some(false)) {
                text.push_str(". Snapshot already current. No write needed");
            } else if saved.is_some() {
                text.push_str(". Output saved. Do not repeat the write");
            }
            if error.cleanup.is_some() {
                text.push_str(". Temporary file cleanup also failed");
            }
            return text;
        }
        let (code, _) = error.reason.description();
        let (stage, action) = error.reason.handling(error.role);
        let outcome = if saved.is_some() {
            "saved"
        } else if error.reason == Reason::Publish {
            "unknown"
        } else {
            "failed"
        };
        let mut diagnostic = json!({
            "operation": self.operation, "code": format!("repo_index.{code}"),
            "outcome": outcome, "stage": stage, "action": action,
        });
        if let Some(changed) = saved.and_then(|p| p.changed) {
            diagnostic["changed"] = json!(changed);
        }
        if let Some(kind) = self.query {
            diagnostic["query"] = json!(kind);
        }
        if let Reason::Declaration(
            SchemaMismatch::Target { role } | SchemaMismatch::Multiplicity { role },
        ) = &error.reason
        {
            // Only our static model supplies these role names.
            diagnostic["schema_role"] = json!(role);
        }
        if let Some(role) = error.role {
            diagnostic["role"] = json!(role.name());
        }
        if error.cleanup.is_some() {
            diagnostic["warning"] = json!("repo_index.cleanup");
        }
        diagnostic.to_string()
    }

    pub fn finish(
        &self,
        result: AppResult<Report>,
        mut out: impl Write,
        mut err: impl Write,
    ) -> ExitCode {
        let (data, mut saved) = match result {
            Err(error) => {
                let _ = writeln!(err, "{}", self.failure(&error, None));
                return ExitCode::FAILURE;
            }
            Ok(Report::Different(changes)) if self.json => {
                let report = json!({
                    "operation":"check", "role":"state", "outcome":"different", "count":changes.len(),
                    "code":"repo_index.drift", "stage":"compare", "action":"review_changes",
                });
                let _ = writeln!(err, "{report}");
                return ExitCode::FAILURE;
            }
            Ok(Report::Different(changes)) => {
                for change in changes {
                    if let Err(e) = writeln!(out, "drift: {change}") {
                        let _ =
                            writeln!(err, "{}", self.failure(&Reason::Stdout.caused_by(e), None));
                        break;
                    }
                }
                return ExitCode::FAILURE;
            }
            Ok(Report::Data(data)) => (data, None),
            Ok(Report::Saved(data, published)) => (data, Some(published)),
        };
        if let Err(e) = out.write_all(data.as_bytes()).and_then(|()| out.flush()) {
            let mut error = Reason::Stdout.caused_by(e);
            error.cleanup = saved.as_mut().and_then(|p| p.cleanup.take());
            let _ = writeln!(err, "{}", self.failure(&error, saved.as_ref()));
            return ExitCode::FAILURE;
        }
        if saved.is_some_and(|p| p.cleanup.is_some()) {
            if self.json {
                let warning = json!({
                    "operation":self.operation, "role":"out", "outcome":"saved",
                    "code":"repo_index.cleanup", "stage":"cleanup", "action":"inspect_temporary_file",
                });
                let _ = writeln!(err, "{warning}");
            } else {
                let _ = writeln!(err, "warning: output saved. Temporary file cleanup failed");
            }
        }
        ExitCode::SUCCESS
    }
}
