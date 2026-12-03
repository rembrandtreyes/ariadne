//! Call resolution: decide, for every call site, which definition it runs.
//!
//! A call is linked only on evidence — the scope the name is written in, an
//! import, a qualifier path, or the receiver's type. When the evidence leaves
//! several definitions, or none, the call is labelled and left unlinked.
//! The resolver never picks one of several same-named definitions by
//! proximity or file order.

mod c_family;
pub(crate) mod ecma;
pub mod generic;
mod go;
mod java_cs;
mod java_cs_lib;
mod kotlin;
mod kotlin_std;
pub mod macros;
pub mod model;
mod php;
pub mod pymod;
mod python;
mod ruby;
mod rust;
mod rust_ty;
mod std_rust;
mod std_swift;
mod swift;

use rusqlite::params;

use crate::db::Database;
use crate::parse::types::{CallForm, Language};

use model::{Model, SymId};

/// Why a call was linked, or why it was not. Stored in `calls.resolution`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Label {
    /// Linked: the name resolves to a definition in the same file by the
    /// language's scope rules.
    SameFile,
    /// Linked: the name reaches the definition through an import.
    Import,
    /// Linked: the language's scope rules reach a definition in another
    /// file without an import (same package or namespace).
    Scope,
    /// Linked: a qualifier path (`Type::f`, `module.f`) names the definition.
    Qualified,
    /// Linked: the receiver's type provides the method.
    ReceiverType,
    /// Linked, once to each definition: the receiver is one of several
    /// types (`A | B`), each of which provides its own method, so the call
    /// runs one of them depending on the value. One row per definition;
    /// `calls.candidates` lists them all.
    ReceiverUnion,
    /// Linked: the repository has exactly one definition with this name and
    /// the language gives no scope evidence to prefer.
    NameUnique,
    /// Not linked: several definitions remain possible.
    Ambiguous,
    /// Not linked: the receiver's type or the name could not be determined.
    Unknown,
    /// Not linked: the callee is defined outside the repository.
    External,
    /// Not linked: a language or runtime built-in.
    Builtin,
    /// Not linked: a call through a local value such as a callback.
    Local,
    /// Not linked: a macro invocation.
    Macro,
    /// Not linked: a tuple-struct or enum-variant constructor.
    Constructor,
    /// Not linked: a name passed as a value that reaches no function of
    /// the repository. It may be any value at all, so it is no candidate.
    Value,
}

impl Label {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SameFile => "same_file",
            Self::Import => "import_guided",
            Self::Scope => "scope",
            Self::Qualified => "qualified",
            Self::ReceiverType => "receiver_type",
            Self::ReceiverUnion => "receiver_union",
            Self::NameUnique => "name_unique",
            Self::Ambiguous => "ambiguous",
            Self::Unknown => "unknown",
            Self::External => "external",
            Self::Builtin => "builtin",
            Self::Local => "local",
            Self::Macro => "macro",
            Self::Constructor => "constructor",
            Self::Value => "value",
        }
    }

    /// Confidence stored with the edge. Evidence-backed links are certain as
    /// far as static analysis goes; a link to one of several definitions the
    /// call may run is certain that the call can run it, not that it does;
    /// a unique-name link is a weaker claim.
    fn confidence(self) -> f64 {
        match self {
            Self::SameFile | Self::Import | Self::Scope | Self::Qualified | Self::ReceiverType => {
                1.0
            }
            Self::ReceiverUnion => 0.9,
            Self::NameUnique => 0.8,
            _ => 0.0,
        }
    }
}

/// Labels a linked call can carry.
pub const LINKED_LABELS: &[&str] = &[
    "same_file",
    "import_guided",
    "scope",
    "qualified",
    "receiver_type",
    "receiver_union",
    "name_unique",
];

/// The resolver's verdict on one call site.
#[derive(Debug, Clone)]
pub struct Decision {
    pub target: Option<SymId>,
    pub label: Label,
    /// One line on why, for people and agents.
    pub evidence: String,
    /// Definitions that were still possible: the target alone when linked,
    /// every definition the call may run when linked to several (the
    /// target first), the contenders when ambiguous, same-named methods
    /// when unknown.
    pub candidates: Vec<SymId>,
}

impl Decision {
    pub fn linked(target: SymId, label: Label, evidence: impl Into<String>) -> Self {
        Self {
            target: Some(target),
            label,
            evidence: evidence.into(),
            candidates: vec![target],
        }
    }

    pub fn unlinked(label: Label, evidence: impl Into<String>) -> Self {
        Self {
            target: None,
            label,
            evidence: evidence.into(),
            candidates: Vec::new(),
        }
    }

    /// Linked to each of `targets`, which the call may run depending on
    /// its receiver's value. `targets` is not empty.
    pub fn union(targets: Vec<SymId>, evidence: impl Into<String>) -> Self {
        let count = targets.len();
        Self {
            target: targets.first().copied(),
            label: Label::ReceiverUnion,
            evidence: format!("{} ({count} definitions)", evidence.into()),
            candidates: targets,
        }
    }

    pub fn ambiguous(candidates: Vec<SymId>, evidence: impl Into<String>) -> Self {
        let count = candidates.len();
        Self {
            target: None,
            label: Label::Ambiguous,
            evidence: format!("{} ({count} candidates)", evidence.into()),
            candidates,
        }
    }
}

/// Resolve every call in the index and store the verdicts.
///
/// Recomputes all rows from the stored call-site facts, so running it twice
/// gives the same result, and a watch-mode re-index of one file re-resolves
/// calls from every other file that may now point somewhere else.
/// An import of a JavaScript or TypeScript name that the file it imports
/// from re-exports reaches the definition behind the re-export, in the
/// `imports` table and in the model the resolvers read.
fn link_reexported_imports(conn: &rusqlite::Connection, model: &mut Model) -> anyhow::Result<()> {
    let has_ecma = model.files.iter().any(|f| {
        matches!(
            f.language,
            Some(Language::JavaScript | Language::TypeScript)
        )
    });
    if !has_ecma {
        return Ok(());
    }
    let found = ecma::EcmaResolver::new(model).reexported_imports();
    let mut stmt = conn.prepare("UPDATE imports SET resolved_symbol_id = ?1 WHERE id = ?2")?;
    for (file, index, sym) in found {
        let Some(row) = model
            .imports
            .get_mut(&file)
            .and_then(|rows| rows.get_mut(index))
        else {
            continue;
        };
        row.resolved_symbol = Some(sym);
        stmt.execute(params![model.symbols[sym].id, row.id])?;
    }
    Ok(())
}

pub fn resolve_calls(db: &Database) -> anyhow::Result<()> {
    // The further rows of calls linked to several definitions are written
    // below, from their call site's row; drop the last run's.
    db.conn()
        .execute("DELETE FROM calls WHERE site_id IS NOT NULL", [])?;
    macros::synthesize_macro_functions(db)?;
    let conn = db.conn();
    let mut model = Model::load(conn)?;
    link_reexported_imports(conn, &mut model)?;
    if model.calls.is_empty() {
        return Ok(());
    }

    let has_rust = model
        .files
        .iter()
        .any(|f| f.language == Some(Language::Rust));
    let rust = has_rust.then(|| rust::RustResolver::new(&model));
    let has_python = model
        .files
        .iter()
        .any(|f| f.language == Some(Language::Python));
    let python = has_python.then(|| python::PythonResolver::new(&model));
    let has_ecma = model.files.iter().any(|f| {
        matches!(
            f.language,
            Some(Language::JavaScript | Language::TypeScript)
        )
    });
    let ecma = has_ecma.then(|| ecma::EcmaResolver::new(&model));
    let has_swift = model
        .files
        .iter()
        .any(|f| f.language == Some(Language::Swift));
    let swift = has_swift.then(|| swift::SwiftResolver::new(&model));
    let has_kotlin = model
        .files
        .iter()
        .any(|f| f.language == Some(Language::Kotlin));
    let kotlin = has_kotlin.then(|| kotlin::KotlinResolver::new(&model));
    let has_c_family = model
        .files
        .iter()
        .any(|f| matches!(f.language, Some(Language::C | Language::Cpp)));
    let c_family = has_c_family.then(|| c_family::CFamilyResolver::new(&model));
    let has_ruby = model
        .files
        .iter()
        .any(|f| f.language == Some(Language::Ruby));
    let ruby = has_ruby.then(|| ruby::RubyResolver::new(&model));
    let has_php = model
        .files
        .iter()
        .any(|f| f.language == Some(Language::Php));
    let php = has_php.then(|| php::PhpResolver::new(&model));
    let has_go = model.files.iter().any(|f| f.language == Some(Language::Go));
    let go = has_go.then(|| go::GoResolver::new(&model));
    let has_java_cs = model
        .files
        .iter()
        .any(|f| matches!(f.language, Some(Language::Java | Language::CSharp)));
    let java_cs = has_java_cs.then(|| java_cs::JavaCsResolver::new(&model));
    let generic = generic::GenericResolver::new(&model);

    let mut stmt = conn.prepare(
        "UPDATE calls
         SET callee_symbol_id = ?1, confidence = ?2, resolution = ?3, evidence = ?4,
             candidate_count = ?5, candidates = ?6
         WHERE id = ?7",
    )?;
    // One more row for each further definition a call may run, a copy of
    // the call site's row but for the definition it links to.
    let mut also = conn.prepare(
        "INSERT INTO calls (caller_symbol_id, callee_symbol_id, callee_name, file_id, line,
                            confidence, resolution, col, form, qualifier, receiver,
                            receiver_type, module, arg_count, evidence, candidate_count,
                            candidates, site_id)
         SELECT caller_symbol_id, ?1, callee_name, file_id, line, confidence, resolution, col,
                form, qualifier, receiver, receiver_type, module, arg_count, evidence,
                candidate_count, candidates, id
         FROM calls WHERE id = ?2",
    )?;
    let mut linked = 0usize;
    for call in &model.calls {
        let language = model.files[call.file].language;
        let decision = match language {
            Some(Language::Rust) if call.structured => match &rust {
                Some(rust) => rust.resolve(call),
                None => generic.resolve(call),
            },
            Some(Language::Python) if call.structured => match &python {
                Some(python) => python.resolve(call),
                None => generic.resolve(call),
            },
            Some(Language::JavaScript | Language::TypeScript) if call.structured => match &ecma {
                Some(ecma) => ecma.resolve(call),
                None => generic.resolve(call),
            },
            Some(Language::Swift) if call.structured => match &swift {
                Some(swift) => swift.resolve(call),
                None => generic.resolve(call),
            },
            Some(Language::Kotlin) if call.structured => match &kotlin {
                Some(kotlin) => kotlin.resolve(call),
                None => generic.resolve(call),
            },
            Some(Language::C | Language::Cpp) if call.structured => match &c_family {
                Some(c_family) => c_family.resolve(call),
                None => generic.resolve(call),
            },
            Some(Language::Ruby) if call.structured => match &ruby {
                Some(ruby) => ruby.resolve(call),
                None => generic.resolve(call),
            },
            Some(Language::Php) if call.structured => match &php {
                Some(php) => php.resolve(call),
                None => generic.resolve(call),
            },
            Some(Language::Go) if call.structured => match &go {
                Some(go) => go.resolve(call),
                None => generic.resolve(call),
            },
            Some(Language::Java | Language::CSharp) if call.structured => match &java_cs {
                Some(java_cs) => java_cs.resolve(call),
                None => generic.resolve(call),
            },
            _ => generic.resolve(call),
        };
        // A value is a call only where it names a function; anything else it
        // names says nothing about calls.
        let decision = match decision {
            d if call.form == CallForm::Value
                && (d.target.is_none() || language != Some(Language::Rust)) =>
            {
                Decision::unlinked(Label::Value, "a name passed as a value, not a function")
            }
            d => d,
        };
        if decision.target.is_some() {
            linked += 1;
        }
        let candidate_ids: Vec<i64> = decision
            .candidates
            .iter()
            .map(|&c| model.symbols[c].id)
            .collect();
        let several = decision.label == Label::ReceiverUnion;
        let candidates = ((decision.target.is_none() || several) && !candidate_ids.is_empty())
            .then(|| serde_json::to_string(&candidate_ids))
            .transpose()?;
        stmt.execute(params![
            decision.target.map(|t| model.symbols[t].id),
            decision.label.confidence(),
            decision.label.as_str(),
            decision.evidence,
            candidate_ids.len() as i64,
            candidates,
            call.id,
        ])?;
        if several {
            for &further in candidate_ids.iter().skip(1) {
                also.execute(params![further, call.id])?;
            }
        }
    }

    let total = model.calls.len();
    eprintln!(
        "Call resolution: {linked}/{total} call sites linked on evidence ({:.0}%); the rest are labelled",
        linked as f64 / total as f64 * 100.0
    );
    Ok(())
}
