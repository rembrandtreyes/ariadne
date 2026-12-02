//! `ariadne check`: one verdict for a change.
//!
//! A change is the working tree against a base revision. The repository is
//! indexed twice, once as it was at the base and once as it is now, and the
//! two indexes are compared. What is reported is what the change did: a
//! caller left calling a function that is gone, a call cycle or a rule
//! breach that was not there before, a signature changed under callers
//! that were not touched. Around that the report says what the change
//! reaches and which tests to run.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use anyhow::Context;
use serde::Serialize;
use serde_json::{json, Value};

use crate::config::{ArchRule, RuleSeverity};
use crate::db::Database;

/// Entries listed under one finding, and tests listed in a report before
/// only one test per further file is.
const MAX_RELATED: usize = 25;
const MAX_TESTS: usize = 200;
/// A changed file is high risk when this many functions outside the change
/// and outside tests call into what it touches and no test reaches it.
const MANY_CALLERS: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Verdict {
    Pass,
    Warn,
    Block,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Pass => "PASS",
            Verdict::Warn => "WARN",
            Verdict::Block => "BLOCK",
        }
    }
}

/// A function named in a finding.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Place {
    pub file: String,
    pub line: u32,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    pub level: Verdict,
    /// One of the ids in `RULES`.
    pub rule: &'static str,
    pub message: String,
    pub file: Option<String>,
    pub line: Option<u32>,
    /// The functions the message is about, nearest the cause first.
    pub related: Vec<Place>,
    /// How many more there are than `related` lists.
    pub related_omitted: usize,
}

/// A function whose lines the change touches.
#[derive(Debug, Clone, Serialize)]
pub struct Touched {
    pub file: String,
    pub name: String,
    pub line: u32,
    /// Functions that call it.
    pub callers: usize,
    /// Of those, the ones whose call the change did not touch.
    pub callers_outside_change: usize,
    /// Of those, the ones that are not test code (in a test file): the
    /// count to rank risk by, since a test that calls a function is
    /// coverage rather than a dependant.
    pub callers_outside_change_non_test: usize,
    /// Callers that are test code, whether or not the change touched them.
    pub test_callers: usize,
    /// Functions that reach it through any chain of calls.
    pub reach: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct TestRef {
    pub file: String,
    pub name: String,
    /// For a test found by `call`: calls between the test and the nearest
    /// touched function, 0 when the test itself was changed. For one found
    /// by `import`: imports between its file and the nearest changed file,
    /// 1 when it imports one itself.
    pub distance: u32,
    /// How the test was found. `call`: a chain of calls from it reaches what
    /// the change touched, or its file is part of the change. `import`: no
    /// call does, but its file loads a changed file, directly or through
    /// other files (an import, `require`, `import()`, or a mock of it).
    pub via: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileRisk {
    pub file: String,
    pub level: &'static str,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub verdict: Verdict,
    /// The base revision the working tree is compared with.
    pub base: String,
    pub changed_files: usize,
    pub touched: Vec<Touched>,
    /// Tests to run: those found by `call`, nearest first, then those found
    /// by `import`, nearest first. The first 200, and past those the first
    /// test of every other test file.
    pub affected_tests: Vec<TestRef>,
    /// Tests the change reaches that are not listed; each is in a file that
    /// is.
    pub affected_tests_omitted: usize,
    pub risks: Vec<FileRisk>,
    pub findings: Vec<Finding>,
}

/// The ids a finding can carry, with what each means.
pub const RULES: &[(&str, &str)] = &[
    (
        "broken-callers",
        "A function this change removes or renames is still called, imported or passed along by name.",
    ),
    (
        "new-cycle",
        "The change closes a cycle of calls across files that was not there before.",
    ),
    (
        "rule-violation",
        "The change breaks an architecture rule of ariadne.toml that held before.",
    ),
    (
        "signature-changed",
        "A function's signature changed and callers of it were left as they were.",
    ),
    (
        "file-risk",
        "A changed file is called from many places and no test reaches what changed.",
    ),
    (
        "parse-errors",
        "A changed file has syntax errors, so the index may miss part of it.",
    ),
];

// ---------------------------------------------------------------------------
// The change
// ---------------------------------------------------------------------------

/// One file of the change.
#[derive(Debug, Clone)]
pub struct Change {
    /// Path now, relative to the repository root, with forward slashes.
    pub path: String,
    /// Path at the base, when the file was renamed.
    pub old_path: Option<String>,
    pub deleted: bool,
    /// Changed line ranges in the file as it is now, inclusive. A new file
    /// is one range over all of it.
    pub lines: Vec<(u32, u32)>,
}

struct Changes {
    by_path: HashMap<String, Change>,
    /// Base path of a renamed file to its path now.
    renamed: HashMap<String, String>,
}

impl Changes {
    fn new(changes: &[Change]) -> Self {
        let mut by_path = HashMap::new();
        let mut renamed = HashMap::new();
        for change in changes {
            if let Some(old) = &change.old_path {
                renamed.insert(old.clone(), change.path.clone());
            }
            by_path.insert(change.path.clone(), change.clone());
        }
        Self { by_path, renamed }
    }

    /// Where a base file is now.
    fn now(&self, base_path: &str) -> String {
        self.renamed
            .get(base_path)
            .cloned()
            .unwrap_or_else(|| base_path.to_string())
    }

    /// Is this line of this file part of the change?
    fn covers(&self, file: &str, line: u32) -> bool {
        self.by_path.get(file).is_some_and(|change| {
            change
                .lines
                .iter()
                .any(|&(from, to)| from <= line && line <= to)
        })
    }

    fn touches(&self, file: &str, start: u32, end: u32) -> bool {
        self.by_path.get(file).is_some_and(|change| {
            change
                .lines
                .iter()
                .any(|&(from, to)| from <= end && start <= to)
        })
    }
}

// ---------------------------------------------------------------------------
// An index, as the comparison needs it
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Func {
    id: i64,
    file: String,
    name: String,
    qualified: String,
    start: u32,
    end: u32,
    /// A function a test runner invokes.
    test: bool,
    /// Code that exists for tests: anything in a test file.
    test_code: bool,
    signature: String,
}

impl Func {
    fn place(&self) -> Place {
        Place {
            file: self.file.clone(),
            line: self.start,
            name: self.name.clone(),
        }
    }
}

/// An import as written: the name it brings in and what it reached.
#[derive(Debug, Clone)]
struct Import {
    file: String,
    /// The name it brings into the file (`rj` in `use a::read_json as rj`).
    name: String,
    /// The name it imports (`read_json`).
    original: String,
    module_path: String,
    line: u32,
    /// The symbol it reached, when it reached one in the repository.
    reached: Option<i64>,
    external: bool,
}

struct Snapshot {
    funcs: HashMap<i64, Func>,
    /// (file, qualified name) to id.
    by_key: HashMap<(String, String), i64>,
    /// Callee to (caller, line of the call).
    callers: HashMap<i64, Vec<(i64, u32)>>,
    /// Caller to callees.
    callees: HashMap<i64, Vec<i64>>,
    /// A function defined inside another function, to that function. The
    /// nested one runs when the outer one does (`items.map(nameQuestion)`
    /// passes it by name, which links no call), so what reaches it reaches
    /// the outer one too. A test inside a suite is called by the runner, not
    /// by the suite, and has none.
    enclosing: HashMap<i64, i64>,
    /// Caller to the calls it makes that reach no definition: the name
    /// called, and what is written before it (`other` in `other.send()`).
    unlinked: HashMap<i64, Vec<(String, String)>>,
    imports: Vec<Import>,
    import_graph: super::import_graph::ImportGraph,
}

/// The last segment of a call as written: `a.b.c` and `a::b::c` call `c`.
fn called_name(written: &str) -> &str {
    written.rsplit(['.', ':']).next().unwrap_or(written)
}

fn spaceless(text: &str) -> String {
    text.split_whitespace().collect()
}

impl Snapshot {
    fn load(db: &Database) -> anyhow::Result<Self> {
        let conn = db.conn();
        let mut stmt = conn.prepare(
            "SELECT s.id, f.path, s.name, s.qualified_name, s.line_start, s.line_end,
                    COALESCE(s.decorators, ''), COALESCE(s.signature, ''), s.parent_symbol_id
             FROM symbols s JOIN files f ON f.id = s.file_id
             WHERE s.kind IN ('function', 'method') AND s.name NOT LIKE '<%'
             ORDER BY f.path, s.line_start, s.id",
        )?;
        let mut parents: Vec<(i64, i64)> = Vec::new();
        let rows = stmt.query_map([], |row| {
            let decorators: String = row.get(6)?;
            let parent: Option<i64> = row.get(8)?;
            Ok((
                parent,
                Func {
                    id: row.get(0)?,
                    file: row.get(1)?,
                    name: row.get(2)?,
                    qualified: row.get(3)?,
                    start: row.get(4)?,
                    end: row.get(5)?,
                    test: decorators.contains("\"test_fn\""),
                    test_code: decorators.contains("\"test\""),
                    signature: row.get(7)?,
                },
            ))
        })?;
        let mut funcs = HashMap::new();
        let mut by_key = HashMap::new();
        for row in rows {
            let (parent, func) = row?;
            if let Some(parent) = parent.filter(|_| !func.test) {
                parents.push((func.id, parent));
            }
            by_key
                .entry((func.file.clone(), func.qualified.clone()))
                .or_insert(func.id);
            funcs.insert(func.id, func);
        }

        let enclosing: HashMap<i64, i64> = parents
            .into_iter()
            .filter(|(_, parent)| funcs.contains_key(parent))
            .collect();

        let mut callers: HashMap<i64, Vec<(i64, u32)>> = HashMap::new();
        let mut callees: HashMap<i64, Vec<i64>> = HashMap::new();
        let mut unlinked: HashMap<i64, Vec<(String, String)>> = HashMap::new();
        let mut stmt = conn.prepare(
            "SELECT caller_symbol_id, callee_symbol_id, callee_name, line, resolution,
                    COALESCE(receiver, qualifier, '')
             FROM calls ORDER BY file_id, line, id",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let caller: i64 = row.get(0)?;
            let callee: Option<i64> = row.get(1)?;
            if !funcs.contains_key(&caller) {
                continue;
            }
            match callee {
                Some(callee) if funcs.contains_key(&callee) => {
                    callers
                        .entry(callee)
                        .or_default()
                        .push((caller, row.get(3)?));
                    callees.entry(caller).or_default().push(callee);
                }
                Some(_) => {}
                None => {
                    let resolution: String = row.get(4)?;
                    // Calls the resolver placed outside the repository's
                    // functions for a reason of their own are not candidates.
                    if matches!(
                        resolution.as_str(),
                        "builtin" | "macro" | "constructor" | "local"
                    ) {
                        continue;
                    }
                    let written: String = row.get(2)?;
                    let before: String = row.get(5)?;
                    unlinked
                        .entry(caller)
                        .or_default()
                        .push((called_name(&written).to_string(), spaceless(&before)));
                }
            }
        }
        let mut stmt = conn.prepare(
            "SELECT f.path, i.imported_name, COALESCE(i.original_name, i.imported_name),
                    i.module_path, i.line, i.resolved_symbol_id, COALESCE(i.is_external, 0)
             FROM imports i JOIN files f ON f.id = i.file_id
             ORDER BY f.path, i.line, i.id",
        )?;
        let imports = stmt
            .query_map([], |row| {
                Ok(Import {
                    file: row.get(0)?,
                    name: row.get(1)?,
                    original: row.get(2)?,
                    module_path: row.get(3)?,
                    line: row.get(4)?,
                    reached: row.get(5)?,
                    external: row.get(6)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            funcs,
            by_key,
            callers,
            callees,
            enclosing,
            unlinked,
            imports,
            import_graph: super::import_graph::ImportGraph::load(db)?,
        })
    }

    fn func(&self, id: i64) -> &Func {
        &self.funcs[&id]
    }

    /// What is written before each call of `name` in `caller` that reaches
    /// no definition.
    fn unlinked_calls(&self, caller: i64, name: &str) -> Vec<&str> {
        self.unlinked
            .get(&caller)
            .map(|calls| {
                calls
                    .iter()
                    .filter(|(called, _)| called == name)
                    .map(|(_, before)| before.as_str())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Every function that reaches one of `from`, with its distance: by
    /// calls, and from a nested function to the one it is defined in.
    fn upstream(&self, from: &[i64]) -> HashMap<i64, u32> {
        let mut distance: HashMap<i64, u32> = from.iter().map(|&id| (id, 0)).collect();
        let mut queue: VecDeque<i64> = from.iter().copied().collect();
        while let Some(id) = queue.pop_front() {
            let next = distance[&id] + 1;
            let callers = self.callers.get(&id).map(Vec::as_slice).unwrap_or(&[]);
            let outer = self.enclosing.get(&id).copied();
            for caller in callers.iter().map(|&(c, _)| c).chain(outer) {
                if let std::collections::hash_map::Entry::Vacant(slot) = distance.entry(caller) {
                    slot.insert(next);
                    queue.push_back(caller);
                }
            }
        }
        distance
    }

    /// Groups of functions that call each other in a cycle, each as the
    /// sorted keys of its members.
    fn cycles(&self) -> BTreeSet<Vec<(String, String)>> {
        // Tarjan's strongly connected components, without recursion.
        let mut ids: Vec<i64> = self.funcs.keys().copied().collect();
        ids.sort_unstable();
        let mut index_of: HashMap<i64, usize> = HashMap::new();
        let mut low: HashMap<i64, usize> = HashMap::new();
        let mut on_stack: HashSet<i64> = HashSet::new();
        let mut stack: Vec<i64> = Vec::new();
        let mut next_index = 0usize;
        let mut found = BTreeSet::new();
        let no_callees: Vec<i64> = Vec::new();

        for &root in &ids {
            if index_of.contains_key(&root) {
                continue;
            }
            let mut work: Vec<(i64, usize)> = vec![(root, 0)];
            while let Some(&mut (node, ref mut at)) = work.last_mut() {
                if *at == 0 {
                    index_of.insert(node, next_index);
                    low.insert(node, next_index);
                    next_index += 1;
                    stack.push(node);
                    on_stack.insert(node);
                }
                let callees = self.callees.get(&node).unwrap_or(&no_callees);
                if let Some(&callee) = callees.get(*at) {
                    *at += 1;
                    if !index_of.contains_key(&callee) {
                        work.push((callee, 0));
                    } else if on_stack.contains(&callee) {
                        let reached = index_of[&callee].min(low[&node]);
                        low.insert(node, reached);
                    }
                    continue;
                }
                work.pop();
                if let Some(&(parent, _)) = work.last() {
                    let reached = low[&node].min(low[&parent]);
                    low.insert(parent, reached);
                }
                if low[&node] == index_of[&node] {
                    let mut members = Vec::new();
                    while let Some(member) = stack.pop() {
                        on_stack.remove(&member);
                        members.push(member);
                        if member == node {
                            break;
                        }
                    }
                    let recursive = members.len() == 1
                        && self.callees.get(&node).is_some_and(|c| c.contains(&node));
                    if members.len() > 1 || recursive {
                        let mut keys: Vec<(String, String)> = members
                            .iter()
                            .map(|id| {
                                let f = self.func(*id);
                                (f.file.clone(), f.qualified.clone())
                            })
                            .collect();
                        keys.sort();
                        found.insert(keys);
                    }
                }
            }
        }
        found
    }
}

// ---------------------------------------------------------------------------
// The comparison
// ---------------------------------------------------------------------------

fn finding(
    level: Verdict,
    rule: &'static str,
    message: String,
    at: Option<&Place>,
    mut related: Vec<Place>,
) -> Finding {
    related.sort();
    related.dedup();
    let omitted = related.len().saturating_sub(MAX_RELATED);
    related.truncate(MAX_RELATED);
    Finding {
        level,
        rule,
        message,
        file: at.map(|p| p.file.clone()),
        line: at.map(|p| p.line),
        related,
        related_omitted: omitted,
    }
}

/// Is `f` declared inside another of the tests of its file (an `it` in a
/// `describe`)?
fn inside_another_test(f: &Func, tests_here: &[&&Func]) -> bool {
    tests_here.iter().any(|g| {
        g.id != f.id && g.start <= f.start && f.end <= g.end && g.end - g.start > f.end - f.start
    })
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Compare the index of the base with the index of the working tree.
///
/// `base` and `head` are indexes of the same repository at the two ends of
/// the change; `changes` says which files and lines differ; `rules` are
/// the architecture rules as they are now.
pub fn check(
    base: &Database,
    head: &Database,
    changes: &[Change],
    rules: &[ArchRule],
    base_name: &str,
) -> anyhow::Result<Report> {
    let diff = Changes::new(changes);
    let old = Snapshot::load(base)?;
    let new = Snapshot::load(head)?;
    let mut findings = Vec::new();

    // --- Functions that are gone, and who still calls them ---------------
    let mut removed: Vec<&Func> = old
        .funcs
        .values()
        .filter(|f| {
            !new.by_key
                .contains_key(&(diff.now(&f.file), f.qualified.clone()))
        })
        .collect();
    removed.sort_by(|a, b| (&a.file, a.start).cmp(&(&b.file, b.start)));
    // Imports of the head that reach nothing, by where they are and what
    // they name.
    let mut unreached_imports: HashMap<(&str, &str, &str), Vec<&Import>> = HashMap::new();
    for import in &new.imports {
        if import.reached.is_none() && !import.external {
            unreached_imports
                .entry((&import.file, &import.module_path, &import.original))
                .or_default()
                .push(import);
        }
    }
    for gone in removed {
        let mut still_calling = Vec::new();
        for &(caller, _) in old.callers.get(&gone.id).map(Vec::as_slice).unwrap_or(&[]) {
            let was = old.func(caller);
            let key = (diff.now(&was.file), was.qualified.clone());
            let Some(&now) = new.by_key.get(&key) else {
                continue;
            };
            // A call by this name that reaches nothing now. One that reached
            // nothing before the change either was never known to be a call
            // of the function that is gone: the caller may hold calls to a
            // namesake, on a value whose type the source does not give.
            let mut never_linked = old.unlinked_calls(caller, &gone.name);
            let dangling = new
                .unlinked_calls(now, &gone.name)
                .into_iter()
                .any(
                    |written| match never_linked.iter().position(|was| *was == written) {
                        Some(found) => {
                            never_linked.swap_remove(found);
                            false
                        }
                        None => true,
                    },
                );
            if dangling {
                still_calling.push(new.func(now).place());
            }
        }
        // An import that reached the function before and reaches nothing
        // now, where it was and under the name it had: the file no longer
        // builds, whether or not a call is left. A file already named for
        // a call left behind is not named again for its import.
        let calling_files: HashSet<String> = still_calling.iter().map(|p| p.file.clone()).collect();
        let mut still_importing = Vec::new();
        for was in old.imports.iter().filter(|i| i.reached == Some(gone.id)) {
            let file = diff.now(&was.file);
            if calling_files.contains(&file) {
                continue;
            }
            let key = (
                file.as_str(),
                was.module_path.as_str(),
                was.original.as_str(),
            );
            for now in unreached_imports
                .get(&key)
                .map(Vec::as_slice)
                .unwrap_or(&[])
            {
                still_importing.push(Place {
                    file: now.file.clone(),
                    line: now.line,
                    name: now.name.clone(),
                });
            }
        }
        still_calling.sort();
        still_calling.dedup();
        still_importing.sort();
        still_importing.dedup();
        if still_calling.is_empty() && still_importing.is_empty() {
            continue;
        }
        let mut uses = Vec::new();
        if !still_calling.is_empty() {
            uses.push(format!(
                "{} still {} it",
                plural(still_calling.len(), "function", "functions"),
                if still_calling.len() == 1 {
                    "calls"
                } else {
                    "call"
                },
            ));
        }
        if !still_importing.is_empty() {
            let files: BTreeSet<&str> = still_importing.iter().map(|p| p.file.as_str()).collect();
            uses.push(format!(
                "{} still {} it",
                plural(files.len(), "file", "files"),
                if files.len() == 1 {
                    "imports"
                } else {
                    "import"
                },
            ));
        }
        let at = still_calling.first().or(still_importing.first()).cloned();
        let mut related = still_calling;
        related.extend(still_importing);
        findings.push(finding(
            Verdict::Block,
            "broken-callers",
            format!(
                "`{}` ({}) is removed or renamed by this change, but {}.",
                gone.name,
                gone.file,
                uses.join(" and "),
            ),
            at.as_ref(),
            related,
        ));
    }

    // --- Signatures changed under callers that were not touched ----------
    // A file can hold several functions of one qualified name: two types of
    // the same name in different modules, two `impl`s chosen by `cfg`. So a
    // function is matched with the base by its signature as well, and has
    // changed only when no function of its name had that signature before
    // and the name stands for as many functions as it did.
    let mut signatures_before: HashMap<(String, &str), Vec<String>> = HashMap::new();
    for was in old.funcs.values() {
        signatures_before
            .entry((diff.now(&was.file), was.qualified.as_str()))
            .or_default()
            .push(spaceless(&was.signature));
    }
    let mut count_now: HashMap<(&str, &str), usize> = HashMap::new();
    for now in new.funcs.values() {
        *count_now
            .entry((now.file.as_str(), now.qualified.as_str()))
            .or_default() += 1;
    }
    let mut kept: Vec<&Func> = new
        .funcs
        .values()
        .filter(|now| {
            signatures_before
                .get(&(now.file.clone(), now.qualified.as_str()))
                .is_some_and(|before| {
                    before.len() == count_now[&(now.file.as_str(), now.qualified.as_str())]
                        && !before.contains(&spaceless(&now.signature))
                })
        })
        .collect();
    kept.sort_by(|a, b| (&a.file, a.start).cmp(&(&b.file, b.start)));
    for now in kept {
        let untouched: Vec<Place> = new
            .callers
            .get(&now.id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
            .iter()
            .filter(|&&(caller, line)| !diff.covers(&new.func(caller).file, line))
            .map(|&(caller, _)| new.func(caller).place())
            .collect();
        if !untouched.is_empty() {
            let mut distinct = untouched.clone();
            distinct.sort();
            distinct.dedup();
            findings.push(finding(
                Verdict::Warn,
                "signature-changed",
                format!(
                    "The signature of `{}` changed, and {} it {} not touched by this change.",
                    now.name,
                    plural(distinct.len(), "function that calls", "functions that call"),
                    if distinct.len() == 1 { "was" } else { "were" },
                ),
                Some(&now.place()),
                untouched,
            ));
        }
    }

    // --- Call cycles that were not there before ---------------------------
    let before: BTreeSet<Vec<(String, String)>> = old
        .cycles()
        .into_iter()
        .map(|cycle| {
            let mut moved: Vec<(String, String)> = cycle
                .into_iter()
                .map(|(file, name)| (diff.now(&file), name))
                .collect();
            moved.sort();
            moved
        })
        .collect();
    for cycle in new.cycles() {
        let in_change = cycle
            .iter()
            .any(|(file, _)| diff.by_path.contains_key(file));
        // Functions of one file calling each other, or one calling itself,
        // is how recursion is written. A cycle is reported when it runs
        // through more than one file.
        let files: BTreeSet<&String> = cycle.iter().map(|(file, _)| file).collect();
        if before.contains(&cycle) || !in_change || files.len() < 2 {
            continue;
        }
        let members: Vec<Place> = cycle
            .iter()
            .filter_map(|key| new.by_key.get(key))
            .map(|id| new.func(*id).place())
            .collect();
        let names: Vec<String> = members.iter().map(|m| format!("`{}`", m.name)).collect();
        let at = members.first().cloned();
        findings.push(finding(
            Verdict::Warn,
            "new-cycle",
            format!(
                "This change closes a cycle of calls among {} in {}: {}.",
                plural(members.len(), "function", "functions"),
                plural(files.len(), "file", "files"),
                names.iter().take(6).cloned().collect::<Vec<_>>().join(", ")
            ),
            at.as_ref(),
            members,
        ));
    }

    // --- Architecture rules that held before ------------------------------
    if !rules.is_empty() {
        let key = |v: &super::arch_rules::RuleViolation, from: String| {
            (
                v.rule_name.clone(),
                from,
                v.to_file.clone(),
                v.to_symbol.clone().unwrap_or_default(),
            )
        };
        let held_before: HashSet<_> = super::arch_rules::check_rules(base, rules)?
            .violations
            .iter()
            .map(|v| key(v, diff.now(&v.from_file)))
            .collect();
        let severity: HashMap<&str, &RuleSeverity> = rules
            .iter()
            .map(|rule| (rule.name.as_str(), &rule.severity))
            .collect();
        let mut seen = HashSet::new();
        for violation in super::arch_rules::check_rules(head, rules)?.violations {
            let this = key(&violation, violation.from_file.clone());
            if held_before.contains(&this) || !seen.insert(this) {
                continue;
            }
            let level = match severity.get(violation.rule_name.as_str()) {
                Some(RuleSeverity::Warning) => Verdict::Warn,
                _ => Verdict::Block,
            };
            let at = Place {
                file: violation.from_file.clone(),
                line: violation.line.unwrap_or(1),
                name: violation.to_symbol.clone().unwrap_or_default(),
            };
            findings.push(finding(
                level,
                "rule-violation",
                format!(
                    "Rule `{}`: {} now depends on {}{}.",
                    violation.rule_name,
                    violation.from_file,
                    violation.to_file,
                    violation
                        .to_symbol
                        .as_deref()
                        .map(|s| format!(" (`{s}`)"))
                        .unwrap_or_default(),
                ),
                Some(&at),
                Vec::new(),
            ));
        }
    }

    // --- What the change touches and reaches -------------------------------
    let mut touched_funcs: Vec<&Func> = new
        .funcs
        .values()
        .filter(|f| diff.touches(&f.file, f.start, f.end))
        .collect();
    touched_funcs.sort_by(|a, b| (&a.file, a.start).cmp(&(&b.file, b.start)));
    let touched: Vec<Touched> = touched_funcs
        .iter()
        .map(|f| {
            let calls = new.callers.get(&f.id).map(Vec::as_slice).unwrap_or(&[]);
            let callers: HashSet<i64> = calls.iter().map(|&(c, _)| c).collect();
            let outside: HashSet<i64> = calls
                .iter()
                .filter(|&&(c, line)| !diff.covers(&new.func(c).file, line))
                .map(|&(c, _)| c)
                .collect();
            Touched {
                file: f.file.clone(),
                name: f.name.clone(),
                line: f.start,
                callers: callers.len(),
                callers_outside_change: outside.len(),
                callers_outside_change_non_test: outside
                    .iter()
                    .filter(|&&c| !new.func(c).test_code)
                    .count(),
                test_callers: callers.iter().filter(|&&c| new.func(c).test_code).count(),
                reach: new.upstream(&[f.id]).len() - 1,
            }
        })
        .collect();

    let touched_ids: Vec<i64> = touched_funcs.iter().map(|f| f.id).collect();
    let mut reached = new.upstream(&touched_ids);
    // A test file the change touched runs again, whichever of its lines
    // changed (an import, a setup line): its outermost tests are listed as
    // changed themselves.
    let mut funcs_by_file: HashMap<&str, Vec<&Func>> = HashMap::new();
    for f in new.funcs.values() {
        funcs_by_file.entry(f.file.as_str()).or_default().push(f);
    }
    for (path, change) in &diff.by_path {
        let Some(funcs) = funcs_by_file.get(path.as_str()) else {
            continue;
        };
        if change.deleted || !funcs.iter().all(|f| f.test_code) {
            continue;
        }
        let tests_here: Vec<&&Func> = funcs.iter().filter(|f| f.test).collect();
        if tests_here.iter().any(|f| reached.get(&f.id) == Some(&0)) {
            continue;
        }
        for f in &tests_here {
            if !inside_another_test(f, &tests_here) {
                reached.insert(f.id, 0);
            }
        }
    }
    let mut tests: Vec<TestRef> = reached
        .iter()
        .map(|(id, distance)| (new.func(*id), *distance))
        .filter(|(f, _)| f.test)
        .map(|(f, distance)| TestRef {
            file: f.file.clone(),
            name: f.name.clone(),
            distance,
            via: "call",
        })
        .collect();
    tests.sort_by(|a, b| (a.distance, &a.file, &a.name).cmp(&(b.distance, &b.file, &b.name)));

    // Test files no call reaches that load a changed file: by the import
    // graph of the working tree, and of the base for files the change
    // deleted or moved, which nothing can import now.
    let found_files: HashSet<String> = tests.iter().map(|t| t.file.clone()).collect();
    let mut loading: HashMap<String, u32> = HashMap::new();
    let now_paths: Vec<&str> = diff
        .by_path
        .values()
        .filter(|c| !c.deleted)
        .map(|c| c.path.as_str())
        .collect();
    let gone_paths: Vec<&str> = diff
        .by_path
        .values()
        .filter_map(|c| match (&c.old_path, c.deleted) {
            (Some(old), _) => Some(old.as_str()),
            (None, true) => Some(c.path.as_str()),
            (None, false) => None,
        })
        .collect();
    let mut keep = |file: String, depth: u32| {
        let slot = loading.entry(file).or_insert(depth);
        *slot = (*slot).min(depth);
    };
    for (file, depth) in new.import_graph.importers(&now_paths) {
        keep(file, depth);
    }
    if !gone_paths.is_empty() {
        for (file, depth) in old.import_graph.importers(&gone_paths) {
            keep(diff.now(&file), depth);
        }
    }
    let mut by_import: Vec<TestRef> = Vec::new();
    for (file, depth) in loading {
        if found_files.contains(&file) {
            continue;
        }
        let Some(funcs) = funcs_by_file.get(file.as_str()) else {
            continue;
        };
        let tests_here: Vec<&&Func> = funcs.iter().filter(|f| f.test).collect();
        for f in &tests_here {
            if !inside_another_test(f, &tests_here) {
                by_import.push(TestRef {
                    file: f.file.clone(),
                    name: f.name.clone(),
                    distance: depth,
                    via: "import",
                });
            }
        }
    }
    by_import.sort_by(|a, b| (a.distance, &a.file, &a.name).cmp(&(b.distance, &b.file, &b.name)));
    tests.extend(by_import);
    // Test runners select by file: past the nearest `MAX_TESTS`, the
    // nearest test of each file not yet named is still listed, so every
    // test file the change reaches is in the list.
    let reached_tests = tests.len();
    let mut named_files: HashSet<String> = HashSet::new();
    let mut listed = Vec::new();
    for (rank, test) in tests.into_iter().enumerate() {
        let new_file = named_files.insert(test.file.clone());
        if rank < MAX_TESTS || new_file {
            listed.push(test);
        }
    }
    let tests_omitted = reached_tests - listed.len();
    let tests = listed;

    // --- Risk of each changed file ------------------------------------------
    // Count of syntax errors, and the line of the first, by file.
    let parse_errors: HashMap<String, (u32, Option<u32>)> = {
        let mut stmt = head.conn().prepare(
            "SELECT path, parse_error_count, parse_error_line FROM files
             WHERE parse_error_count > 0",
        )?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?))))?;
        rows.collect::<Result<_, _>>()?
    };
    let mut by_file: BTreeMap<&str, Vec<&Func>> = BTreeMap::new();
    for f in &touched_funcs {
        by_file.entry(f.file.as_str()).or_default().push(f);
    }
    let mut risks = Vec::new();
    let mut paths: Vec<&String> = diff
        .by_path
        .iter()
        .filter(|(_, change)| !change.deleted)
        .map(|(path, _)| path)
        .collect();
    paths.sort();
    for path in paths {
        let funcs = by_file.get(path.as_str()).cloned().unwrap_or_default();
        let ids: Vec<i64> = funcs.iter().map(|f| f.id).collect();
        // Callers outside the change, tests left out: a test calling the
        // file's functions is coverage, not something that depends on them.
        let mut outside: HashSet<i64> = HashSet::new();
        let mut outside_tests: HashSet<i64> = HashSet::new();
        for f in &funcs {
            for &(caller, line) in new.callers.get(&f.id).map(Vec::as_slice).unwrap_or(&[]) {
                let caller_func = new.func(caller);
                if diff.covers(&caller_func.file, line) {
                    continue;
                }
                if caller_func.test_code {
                    outside_tests.insert(caller);
                } else {
                    outside.insert(caller);
                }
            }
        }
        let reaching_tests = new
            .upstream(&ids)
            .keys()
            .filter(|id| new.func(**id).test)
            .count();
        let mut reasons = Vec::new();
        if !outside.is_empty() {
            reasons.push(format!(
                "{} outside the change and outside tests {} what it touches",
                plural(outside.len(), "function", "functions"),
                if outside.len() == 1 { "calls" } else { "call" }
            ));
        }
        if !outside_tests.is_empty() {
            reasons.push(format!(
                "{} outside the change {} it",
                plural(outside_tests.len(), "test function", "test functions"),
                if outside_tests.len() == 1 {
                    "calls"
                } else {
                    "call"
                }
            ));
        }
        if !funcs.is_empty() && reaching_tests == 0 {
            reasons.push("no test reaches what changed".to_string());
        }
        if let Some(&(errors, first_line)) = parse_errors.get(path.as_str()) {
            reasons.push(format!(
                "{} in the file",
                plural(errors as usize, "syntax error", "syntax errors")
            ));
            let line = first_line.unwrap_or(1);
            findings.push(finding(
                Verdict::Warn,
                "parse-errors",
                format!(
                    "{path} has {}, the first at line {line}: the index may miss functions \
                     or calls in it.",
                    plural(errors as usize, "syntax error", "syntax errors")
                ),
                Some(&Place {
                    file: path.clone(),
                    line,
                    name: String::new(),
                }),
                Vec::new(),
            ));
        }
        let untested = !funcs.is_empty() && reaching_tests == 0;
        let level = if outside.len() >= MANY_CALLERS && untested {
            "high"
        } else if outside.len() >= MANY_CALLERS || (!outside.is_empty() && untested) {
            "medium"
        } else {
            "low"
        };
        if level == "high" {
            findings.push(finding(
                Verdict::Warn,
                "file-risk",
                format!(
                    "{path}: {} outside the change and outside tests call what it touches, \
                     and no test reaches it.",
                    plural(outside.len(), "function", "functions")
                ),
                Some(&Place {
                    file: path.clone(),
                    line: funcs.first().map(|f| f.start).unwrap_or(1),
                    name: String::new(),
                }),
                outside.iter().map(|id| new.func(*id).place()).collect(),
            ));
        }
        risks.push(FileRisk {
            file: path.clone(),
            level,
            reasons,
        });
    }

    findings.sort_by(|a, b| {
        (std::cmp::Reverse(a.level), a.rule, &a.file, a.line).cmp(&(
            std::cmp::Reverse(b.level),
            b.rule,
            &b.file,
            b.line,
        ))
    });
    let verdict = findings
        .iter()
        .map(|f| f.level)
        .max()
        .unwrap_or(Verdict::Pass);
    Ok(Report {
        verdict,
        base: base_name.to_string(),
        changed_files: changes.len(),
        touched,
        affected_tests: tests,
        affected_tests_omitted: tests_omitted,
        risks,
        findings,
    })
}

// ---------------------------------------------------------------------------
// From a repository
// ---------------------------------------------------------------------------

/// A directory that is removed when it goes out of scope, and is no other
/// `Scratch`'s: checks running at once in one process each get their own.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> anyhow::Result<Self> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = std::env::temp_dir();
        loop {
            let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = dir.join(format!("ariadne-check-{}-{n}", std::process::id()));
            // Made here or not at all, so never shared; one left by an
            // earlier process with this id is passed over.
            match std::fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(error).context("could not make a scratch directory");
                }
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The base of a range. The other end is always the working tree, which is
/// what the index describes.
fn base_of(range: &str) -> anyhow::Result<&str> {
    match range.split_once("..") {
        None => Ok(range),
        Some((base, "HEAD" | "")) => Ok(base.trim_end_matches('.')),
        Some((_, head)) => anyhow::bail!(
            "`ariadne check` compares a base with the working tree, which is what the index \
             describes; `{head}` is not it. Check `{head}` out and give the base alone."
        ),
    }
}

fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// The files of the working tree that differ from `base`, with the changed
/// lines of each, for the part of the repository under `prefix`.
fn changes_since(
    repo: &git2::Repository,
    base: &git2::Tree<'_>,
    prefix: &Path,
) -> anyhow::Result<Vec<Change>> {
    let mut options = git2::DiffOptions::new();
    options
        .include_untracked(true)
        .recurse_untracked_dirs(true)
        .context_lines(0);
    let mut diff = repo.diff_tree_to_workdir_with_index(Some(base), Some(&mut options))?;
    let mut find = git2::DiffFindOptions::new();
    find.renames(true);
    diff.find_similar(Some(&mut find))?;

    let under = |path: Option<&Path>| -> Option<String> {
        let path = path?;
        let inside = path.strip_prefix(prefix).ok()?;
        Some(slashed(inside))
    };
    let mut changes: BTreeMap<String, Change> = BTreeMap::new();
    for (at, delta) in diff.deltas().enumerate() {
        let new_path = under(delta.new_file().path());
        let old_path = under(delta.old_file().path());
        let deleted = delta.status() == git2::Delta::Deleted;
        let Some(path) = (if deleted { old_path.clone() } else { new_path }) else {
            continue;
        };
        if path.starts_with(".ariadne.db") {
            continue;
        }
        let mut lines = Vec::new();
        if !deleted {
            match git2::Patch::from_diff(&diff, at)? {
                Some(patch) => {
                    for hunk in 0..patch.num_hunks() {
                        let (header, _) = patch.hunk(hunk)?;
                        let start = header.new_start().max(1);
                        // A hunk that only deletes has no lines of its own:
                        // it sits at the line the deletion happened on.
                        let count = header.new_lines().max(1);
                        lines.push((start, start + count - 1));
                    }
                }
                // No text patch (a new untracked file, a binary): all of it.
                None => lines.push((1, u32::MAX)),
            }
            if lines.is_empty() {
                lines.push((1, u32::MAX));
            }
        }
        let renamed = delta.status() == git2::Delta::Renamed && old_path.as_deref() != Some(&path);
        changes.insert(
            path.clone(),
            Change {
                path,
                old_path: if renamed { old_path } else { None },
                deleted,
                lines,
            },
        );
    }
    Ok(changes.into_values().collect())
}

/// Write the files of `tree` under `prefix` into `into`.
fn export(
    repo: &git2::Repository,
    tree: &git2::Tree<'_>,
    prefix: &Path,
    into: &Path,
) -> anyhow::Result<()> {
    let mut failure = None;
    tree.walk(git2::TreeWalkMode::PreOrder, |dir, entry| {
        if entry.kind() != Some(git2::ObjectType::Blob) {
            return git2::TreeWalkResult::Ok;
        }
        let Ok(name) = entry.name() else {
            return git2::TreeWalkResult::Ok;
        };
        let path = Path::new(dir).join(name);
        let Ok(inside) = path.strip_prefix(prefix) else {
            return git2::TreeWalkResult::Ok;
        };
        let written = (|| -> anyhow::Result<()> {
            let blob = repo.find_blob(entry.id())?;
            let target = into.join(inside);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(target, blob.content())?;
            Ok(())
        })();
        match written {
            Ok(()) => git2::TreeWalkResult::Ok,
            Err(e) => {
                failure = Some(e);
                git2::TreeWalkResult::Abort
            }
        }
    })?;
    match failure {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// The verdict of the working tree of the repository at `root` against the
/// base of `range` (`HEAD`, `origin/main`, `origin/main..HEAD`).
///
/// The index in `.ariadne.db` is built when missing and caught up with the
/// working tree first. The base revision is exported to a scratch
/// directory and indexed in memory; the repository itself is not touched.
pub fn check_repository(root: &Path, range: &str) -> anyhow::Result<Report> {
    let root = std::fs::canonicalize(root)
        .with_context(|| format!("no such directory: {}", root.display()))?;
    let base_name = base_of(range)?;
    let repo = git2::Repository::discover(&root)
        .with_context(|| format!("{} is not in a git repository", root.display()))?;
    let workdir = repo
        .workdir()
        .context("the repository has no working tree")?;
    let workdir = std::fs::canonicalize(workdir)?;
    let prefix = root
        .strip_prefix(&workdir)
        .unwrap_or(Path::new(""))
        .to_path_buf();
    let base_tree = repo
        .revparse_single(base_name)
        .with_context(|| format!("unknown revision `{base_name}`"))?
        .peel_to_tree()?;

    let changes = changes_since(&repo, &base_tree, &prefix)?;

    // The working tree's index: built when missing, caught up otherwise.
    let db_path = root.join(crate::commands::DB_FILENAME);
    let existed = db_path.exists();
    let head = Database::open(&db_path)?;
    let config = crate::config::repo::load(&root)?;
    if existed {
        crate::mcp::freshness::reconcile(&head, &root, &config)?;
    } else {
        crate::commands::index::build_index(&head, &root)?;
    }

    // The base, indexed from a copy of its files.
    let scratch = Scratch::new()?;
    export(&repo, &base_tree, &prefix, &scratch.0)?;
    let base = Database::open_in_memory()?;
    crate::commands::index::build_index(&base, &scratch.0)?;

    check(&base, &head, &changes, &config.rules, base_name)
}

// ---------------------------------------------------------------------------
// Output
// ---------------------------------------------------------------------------

/// The report as Markdown, for a pull request comment or a terminal.
pub fn to_markdown(report: &Report) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "## Ariadne check: {}\n\n",
        report.verdict.as_str()
    ));
    out.push_str(&format!(
        "{} against `{}`. {} touched, {} to run.\n",
        plural(report.changed_files, "file changed", "files changed"),
        report.base,
        plural(report.touched.len(), "function", "functions"),
        plural(
            report.affected_tests.len() + report.affected_tests_omitted,
            "test",
            "tests"
        ),
    ));
    if !report.findings.is_empty() {
        out.push_str("\n### Findings\n\n");
        for f in &report.findings {
            let at = match (&f.file, f.line) {
                (Some(file), Some(line)) => format!(" ({file}:{line})"),
                _ => String::new(),
            };
            out.push_str(&format!(
                "- **{}** `{}`: {}{at}\n",
                f.level.as_str(),
                f.rule,
                f.message
            ));
            for place in &f.related {
                out.push_str(&format!(
                    "  - `{}` at {}:{}\n",
                    place.name, place.file, place.line
                ));
            }
            if f.related_omitted > 0 {
                out.push_str(&format!("  - and {} more\n", f.related_omitted));
            }
        }
    }
    if !report.touched.is_empty() {
        out.push_str("\n### What the change touches\n\n");
        out.push_str(
            "| Function | File | Callers | Not in this change or tests | Tests calling | Reached by |\n\
             |---|---|---|---|---|---|\n",
        );
        for t in report.touched.iter().take(30) {
            out.push_str(&format!(
                "| `{}` | {}:{} | {} | {} | {} | {} |\n",
                t.name,
                t.file,
                t.line,
                t.callers,
                t.callers_outside_change_non_test,
                t.test_callers,
                t.reach
            ));
        }
        if report.touched.len() > 30 {
            out.push_str(&format!(
                "\nand {} more functions.\n",
                report.touched.len() - 30
            ));
        }
    }
    if !report.affected_tests.is_empty() {
        out.push_str("\n### Tests to run, nearest first\n\n");
        for t in report.affected_tests.iter().take(20) {
            out.push_str(&format!(
                "- `{}` in {} ({})\n",
                t.name,
                t.file,
                match (t.via, t.distance) {
                    ("import", 1) => "imports a changed file".to_string(),
                    ("import", n) => format!("{n} imports from a changed file"),
                    (_, 0) => "changed itself".to_string(),
                    (_, 1) => "calls a changed function".to_string(),
                    (_, n) => format!("{n} calls away"),
                }
            ));
        }
        let more = report.affected_tests.len().saturating_sub(20) + report.affected_tests_omitted;
        if more > 0 {
            out.push_str(&format!("- and {more} more\n"));
        }
    }
    let risky: Vec<&FileRisk> = report.risks.iter().filter(|r| r.level != "low").collect();
    if !risky.is_empty() {
        out.push_str("\n### Files at risk\n\n");
        for risk in risky {
            out.push_str(&format!(
                "- {} ({}): {}\n",
                risk.file,
                risk.level,
                risk.reasons.join("; ")
            ));
        }
    }
    out
}

/// The report as SARIF 2.1.0, for code-scanning tools.
pub fn to_sarif(report: &Report) -> Value {
    let location = |file: &str, line: u32| {
        json!({
            "physicalLocation": {
                "artifactLocation": {"uri": file},
                "region": {"startLine": line.max(1)},
            }
        })
    };
    let results: Vec<Value> = report
        .findings
        .iter()
        .map(|f| {
            let mut result = json!({
                "ruleId": f.rule,
                "level": if f.level == Verdict::Block { "error" } else { "warning" },
                "message": {"text": f.message},
            });
            if let (Some(file), Some(line)) = (&f.file, f.line) {
                result["locations"] = json!([location(file, line)]);
            }
            if !f.related.is_empty() {
                result["relatedLocations"] = f
                    .related
                    .iter()
                    .enumerate()
                    .map(|(id, place)| {
                        let mut entry = location(&place.file, place.line);
                        entry["id"] = json!(id);
                        entry["message"] = json!({"text": place.name});
                        entry
                    })
                    .collect();
            }
            result
        })
        .collect();
    json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {"driver": {
                "name": "ariadne",
                "informationUri": env!("CARGO_PKG_REPOSITORY"),
                "version": env!("CARGO_PKG_VERSION"),
                "rules": RULES.iter().map(|(id, text)| json!({
                    "id": id,
                    "shortDescription": {"text": text},
                })).collect::<Vec<_>>(),
            }},
            "results": results,
            "properties": {"verdict": report.verdict.as_str()},
        }],
    })
}

#[cfg(test)]
mod tests {
    use super::Scratch;
    use std::collections::HashSet;
    use std::sync::{Arc, Barrier};

    /// Two checks in one process (the dashboard serving two requests, or
    /// tests running side by side) each need their own copy of the base:
    /// a shared one is deleted under the other by whichever finishes first.
    ///
    /// A clock alone does not keep them apart: macOS's ticks in
    /// microseconds, so threads released together read the same time.
    #[test]
    fn scratch_directories_made_at_the_same_moment_are_distinct() {
        const THREADS: usize = 16;
        const ROUNDS: usize = 50;
        let mut shared = None;
        for round in 0..ROUNDS {
            let barrier = Arc::new(Barrier::new(THREADS));
            let made: Vec<Scratch> = (0..THREADS)
                .map(|_| {
                    let barrier = Arc::clone(&barrier);
                    std::thread::spawn(move || {
                        barrier.wait();
                        Scratch::new().expect("a scratch directory")
                    })
                })
                .collect::<Vec<_>>()
                .into_iter()
                .map(|thread| thread.join().expect("the thread finished"))
                .collect();
            let paths: HashSet<_> = made.iter().map(|scratch| scratch.0.clone()).collect();
            if paths.len() != THREADS {
                shared = Some((round, THREADS - paths.len()));
                break;
            }
        }
        assert_eq!(shared, None, "(round, directories shared)");

        // Each removes only its own.
        let first = Scratch::new().unwrap();
        let second = Scratch::new().unwrap();
        let first_path = first.0.clone();
        drop(first);
        assert!(!first_path.exists());
        assert!(second.0.is_dir());
    }
}
