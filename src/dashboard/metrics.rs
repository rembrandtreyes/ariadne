//! Dashboard v3 data layer: per-file facts, resolved call edges, file risk
//! metrics, and the module graph, all derived with the shared module/scope
//! rules in [`crate::analysis::scope`].
//!
//! Only resolved call edges (`calls.callee_symbol_id IS NOT NULL`) count.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use crate::analysis::layers::{self, ModuleLayering};
use crate::analysis::scope::{self, Scope, ScopeFilter};
use crate::db::Database;

/// SQLite's default bound-parameter limit is 999; stay well under it.
const ID_CHUNK: usize = 500;

/// One indexed file with the facts every view needs.
#[derive(Debug, Clone)]
pub struct FileFacts {
    pub id: i64,
    pub path: String,
    pub absolute_path: String,
    pub language: String,
    pub lines: i64,
    pub commits: i64,
    pub module: String,
    pub scope: Scope,
    pub symbols: i64,
    pub dead: i64,
}

/// Every indexed file, sorted by path, with lookups by id and path.
#[derive(Debug, Clone, Default)]
pub struct FileTable {
    pub files: Vec<FileFacts>,
    by_id: HashMap<i64, usize>,
    by_path: HashMap<String, usize>,
}

impl FileTable {
    /// Load all files with symbol, dead, and test-symbol counts.
    pub fn load(db: &Database) -> anyhow::Result<Self> {
        let mut stmt = db.conn().prepare(
            "SELECT f.id, f.path, f.absolute_path, f.language, f.line_count, f.commit_count,
                    COUNT(s.id),
                    COALESCE(SUM(CASE WHEN s.is_dead = 1 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN s.is_test = 1 THEN 1 ELSE 0 END), 0)
             FROM files f
             LEFT JOIN symbols s ON s.file_id = f.id
             GROUP BY f.id
             ORDER BY f.path, f.id",
        )?;
        let files = stmt
            .query_map([], |row| {
                let path: String = row.get(1)?;
                let symbols: i64 = row.get(6)?;
                let tests: i64 = row.get(8)?;
                Ok(FileFacts {
                    id: row.get(0)?,
                    module: scope::module_of(&path),
                    scope: scope::scope_of(&path, scope::is_test_majority(tests, symbols)),
                    path,
                    absolute_path: row.get(2)?,
                    language: row.get(3)?,
                    lines: row.get(4)?,
                    commits: row.get(5)?,
                    symbols,
                    dead: row.get(7)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self::from_files(files))
    }

    /// Build a table from already-classified files (sorted by path here).
    pub fn from_files(mut files: Vec<FileFacts>) -> Self {
        files.sort_by(|a, b| a.path.cmp(&b.path).then(a.id.cmp(&b.id)));
        let by_id = files.iter().enumerate().map(|(i, f)| (f.id, i)).collect();
        let mut by_path = HashMap::new();
        for (i, f) in files.iter().enumerate() {
            by_path.entry(f.path.clone()).or_insert(i);
        }
        Self {
            files,
            by_id,
            by_path,
        }
    }

    pub fn file_by_id(&self, id: i64) -> Option<&FileFacts> {
        self.by_id.get(&id).map(|&i| &self.files[i])
    }

    pub fn index_of(&self, id: i64) -> Option<usize> {
        self.by_id.get(&id).copied()
    }

    pub fn by_path(&self, path: &str) -> Option<&FileFacts> {
        self.by_path.get(path).map(|&i| &self.files[i])
    }

    /// Scope of a file id; unknown ids are treated as fixtures (excluded).
    pub fn scope(&self, id: i64) -> Scope {
        self.file_by_id(id)
            .map(|f| f.scope)
            .unwrap_or(Scope::Fixture)
    }
}

/// A resolved call edge with the files of both ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedCall {
    pub caller: i64,
    pub callee: i64,
    pub caller_file: i64,
    pub callee_file: i64,
}

/// Load every resolved call edge, in insertion order.
pub fn load_resolved_calls(db: &Database) -> anyhow::Result<Vec<ResolvedCall>> {
    let mut stmt = db.conn().prepare(
        "SELECT c.caller_symbol_id, c.callee_symbol_id, cs.file_id, ce.file_id
         FROM calls c
         JOIN symbols cs ON cs.id = c.caller_symbol_id
         JOIN symbols ce ON ce.id = c.callee_symbol_id
         WHERE c.callee_symbol_id IS NOT NULL
         ORDER BY c.id",
    )?;
    let rows = stmt
        .query_map([], |row| {
            Ok(ResolvedCall {
                caller: row.get(0)?,
                callee: row.get(1)?,
                caller_file: row.get(2)?,
                callee_file: row.get(3)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Per-file metrics, the object shared by `/api/files`, overview hotspots,
/// `/api/file`, and `/api/module`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileMetrics {
    pub path: String,
    pub absolute_path: String,
    pub module: String,
    pub scope: Scope,
    pub language: String,
    pub lines: i64,
    pub symbols: i64,
    pub dead: i64,
    pub commits: i64,
    /// Cross-file call edges into this file from production files.
    pub callers_prod: i64,
    /// Cross-file call edges into this file from test files.
    pub callers_test: i64,
    pub risk: f64,
}

/// Maxima over production files that normalize the risk score.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct MetricsMax {
    pub commits: i64,
    pub callers_prod: i64,
}

/// Files, resolved calls, and derived per-file metrics for one request.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub files: FileTable,
    pub calls: Vec<ResolvedCall>,
    /// Parallel to `files.files`.
    pub metrics: Vec<FileMetrics>,
    pub max: MetricsMax,
}

impl Snapshot {
    pub fn load(db: &Database) -> anyhow::Result<Self> {
        Ok(Self::from_parts(
            FileTable::load(db)?,
            load_resolved_calls(db)?,
        ))
    }

    /// Derive file metrics from a file table and its resolved calls.
    pub fn from_parts(files: FileTable, calls: Vec<ResolvedCall>) -> Self {
        let n = files.files.len();
        let mut callers_prod = vec![0i64; n];
        let mut callers_test = vec![0i64; n];
        for call in &calls {
            if call.caller_file == call.callee_file {
                continue;
            }
            let Some(target) = files.index_of(call.callee_file) else {
                continue;
            };
            match files.scope(call.caller_file) {
                Scope::Prod => callers_prod[target] += 1,
                Scope::Test => callers_test[target] += 1,
                Scope::Fixture => {}
            }
        }

        let mut max = MetricsMax::default();
        for (i, f) in files.files.iter().enumerate() {
            if f.scope == Scope::Prod {
                max.commits = max.commits.max(f.commits);
                max.callers_prod = max.callers_prod.max(callers_prod[i]);
            }
        }

        let metrics = files
            .files
            .iter()
            .enumerate()
            .map(|(i, f)| FileMetrics {
                path: f.path.clone(),
                absolute_path: f.absolute_path.clone(),
                module: f.module.clone(),
                scope: f.scope,
                language: f.language.clone(),
                lines: f.lines,
                symbols: f.symbols,
                dead: f.dead,
                commits: f.commits,
                callers_prod: callers_prod[i],
                callers_test: callers_test[i],
                risk: scope::file_risk(f.commits, callers_prod[i], max.commits, max.callers_prod),
            })
            .collect();

        Self {
            files,
            calls,
            metrics,
            max,
        }
    }

    /// File metrics in `filter`, sorted by path.
    pub fn metrics_in(&self, filter: ScopeFilter) -> Vec<FileMetrics> {
        self.metrics
            .iter()
            .filter(|m| filter.includes(m.scope))
            .cloned()
            .collect()
    }

    pub fn metrics_for(&self, file_id: i64) -> Option<&FileMetrics> {
        self.files.index_of(file_id).map(|i| &self.metrics[i])
    }

    /// Top files by risk (descending, then path), skipping zero-risk files.
    pub fn hotspots(&self, filter: ScopeFilter, limit: usize) -> Vec<FileMetrics> {
        let mut files: Vec<FileMetrics> = self
            .metrics_in(filter)
            .into_iter()
            .filter(|m| m.risk > 0.0)
            .collect();
        sort_by_risk(&mut files);
        files.truncate(limit);
        files
    }
}

/// Sort file metrics by risk descending, then path.
pub fn sort_by_risk(files: &mut [FileMetrics]) {
    files.sort_by(|a, b| b.risk.total_cmp(&a.risk).then_with(|| a.path.cmp(&b.path)));
}

/// Cross-module call structure between production modules.
#[derive(Debug, Clone, Default)]
pub struct ModuleGraph {
    /// Modules that contain at least one production file, sorted.
    pub prod_modules: Vec<String>,
    /// Cross-module calls between production files, keyed `(from, to)`.
    pub edges: BTreeMap<(String, String), u64>,
    /// Calls from test files into each production module.
    pub test_in: BTreeMap<String, u64>,
    pub layering: ModuleLayering,
}

impl ModuleGraph {
    pub fn build(snapshot: &Snapshot) -> Self {
        let prod_modules: Vec<String> = snapshot
            .files
            .files
            .iter()
            .filter(|f| f.scope == Scope::Prod)
            .map(|f| f.module.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();

        let mut edges: BTreeMap<(String, String), u64> = BTreeMap::new();
        let mut test_in: BTreeMap<String, u64> = BTreeMap::new();
        for call in &snapshot.calls {
            let (Some(from), Some(to)) = (
                snapshot.files.file_by_id(call.caller_file),
                snapshot.files.file_by_id(call.callee_file),
            ) else {
                continue;
            };
            if to.scope != Scope::Prod {
                continue;
            }
            match from.scope {
                Scope::Prod if from.module != to.module => {
                    *edges
                        .entry((from.module.clone(), to.module.clone()))
                        .or_insert(0) += 1;
                }
                Scope::Test => *test_in.entry(to.module.clone()).or_insert(0) += 1,
                _ => {}
            }
        }

        let layering = layers::compute_layers(&prod_modules, &edges);
        Self {
            prod_modules,
            edges,
            test_in,
            layering,
        }
    }

    pub fn is_prod_module(&self, name: &str) -> bool {
        self.prod_modules
            .binary_search_by(|m| m.as_str().cmp(name))
            .is_ok()
    }
}

/// A module on the architecture map (`/api/architecture` `modules` entry).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchModule {
    pub name: String,
    /// Always set for production modules; `null` for the minimal test-module
    /// object `/api/module` returns with `scope=all`.
    pub layer: Option<u32>,
    pub in_cycle: bool,
    pub cycle_id: Option<u32>,
    pub files: i64,
    pub symbols: i64,
    pub lines: i64,
    /// Sum of `files.commit_count` over the module's files — not distinct
    /// commits (a commit touching two files of the module counts twice);
    /// per-commit file sets are not kept after indexing.
    pub commits: i64,
    pub dead: i64,
    pub calls_in: u64,
    pub calls_out: u64,
    pub calls_in_test: u64,
}

/// Sum file facts for the files of `module` whose scope passes `keep`.
fn module_totals(snapshot: &Snapshot, module: &str, keep: impl Fn(Scope) -> bool) -> [i64; 5] {
    let mut t = [0i64; 5];
    for f in &snapshot.files.files {
        if f.module == module && keep(f.scope) {
            t[0] += 1;
            t[1] += f.symbols;
            t[2] += f.lines;
            t[3] += f.commits; // sum, see ArchModule::commits
            t[4] += f.dead;
        }
    }
    t
}

/// Architecture entry for a production module (stats over its prod files).
pub fn arch_module(snapshot: &Snapshot, graph: &ModuleGraph, name: &str) -> ArchModule {
    let [files, symbols, lines, commits, dead] =
        module_totals(snapshot, name, |s| s == Scope::Prod);
    let calls_in = graph
        .edges
        .iter()
        .filter(|((_, to), _)| to == name)
        .map(|(_, n)| n)
        .sum();
    let calls_out = graph
        .edges
        .iter()
        .filter(|((from, _), _)| from == name)
        .map(|(_, n)| n)
        .sum();
    let cycle_id = graph.layering.cycle_of(name);
    ArchModule {
        name: name.to_string(),
        layer: Some(graph.layering.layer_of(name).unwrap_or(0)),
        in_cycle: cycle_id.is_some(),
        cycle_id,
        files,
        symbols,
        lines,
        commits,
        dead,
        calls_in,
        calls_out,
        calls_in_test: graph.test_in.get(name).copied().unwrap_or(0),
    }
}

/// All production modules, top layer first, then by name.
pub fn arch_modules(snapshot: &Snapshot, graph: &ModuleGraph) -> Vec<ArchModule> {
    let mut modules: Vec<ArchModule> = graph
        .prod_modules
        .iter()
        .map(|m| arch_module(snapshot, graph, m))
        .collect();
    modules.sort_by(|a, b| b.layer.cmp(&a.layer).then_with(|| a.name.cmp(&b.name)));
    modules
}

/// Minimal module object for a module with no production files (e.g. the
/// `tests` module under `scope=all`): no layer, never in a cycle, stats over
/// its test files, and calls counted against the other in-scope files.
pub fn minimal_module(snapshot: &Snapshot, name: &str) -> ArchModule {
    let [files, symbols, lines, commits, dead] =
        module_totals(snapshot, name, |s| s == Scope::Test);
    let (mut calls_in, mut calls_out, mut calls_in_test) = (0u64, 0u64, 0u64);
    for call in &snapshot.calls {
        let (Some(from), Some(to)) = (
            snapshot.files.file_by_id(call.caller_file),
            snapshot.files.file_by_id(call.callee_file),
        ) else {
            continue;
        };
        if from.scope == Scope::Fixture || to.scope == Scope::Fixture || from.module == to.module {
            continue;
        }
        if from.module == name {
            calls_out += 1;
        } else if to.module == name {
            match from.scope {
                Scope::Prod => calls_in += 1,
                _ => calls_in_test += 1,
            }
        }
    }
    ArchModule {
        name: name.to_string(),
        layer: None,
        in_cycle: false,
        cycle_id: None,
        files,
        symbols,
        lines,
        commits,
        dead,
        calls_in,
        calls_out,
        calls_in_test,
    }
}

/// Distinct caller symbols of a symbol, split by the caller file's scope.
/// Same-file callers count; fixture callers and self-calls do not.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallerCounts {
    pub prod: i64,
    pub test: i64,
}

/// [`CallerCounts`] for each of `callee_ids` (absent ids have no callers).
pub fn distinct_caller_counts(
    db: &Database,
    files: &FileTable,
    callee_ids: &[i64],
) -> anyhow::Result<HashMap<i64, CallerCounts>> {
    let mut out: HashMap<i64, CallerCounts> = HashMap::new();
    for chunk in callee_ids.chunks(ID_CHUNK) {
        let placeholders = vec!["?"; chunk.len()].join(",");
        let sql = format!(
            "SELECT DISTINCT c.callee_symbol_id, c.caller_symbol_id, cs.file_id
             FROM calls c JOIN symbols cs ON cs.id = c.caller_symbol_id
             WHERE c.callee_symbol_id IN ({placeholders})"
        );
        let mut stmt = db.conn().prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?;
        for row in rows {
            let (callee, caller, caller_file) = row?;
            if callee == caller {
                continue;
            }
            let entry = out.entry(callee).or_default();
            match files.scope(caller_file) {
                Scope::Prod => entry.prod += 1,
                Scope::Test => entry.test += 1,
                Scope::Fixture => {}
            }
        }
    }
    Ok(out)
}

/// Basic symbol columns used across the v3 endpoints.
#[derive(Debug, Clone)]
pub struct SymbolBasics {
    pub id: i64,
    pub file_id: i64,
    pub name: String,
    pub qualified_name: String,
    pub kind: String,
    pub line_start: u32,
    pub line_end: u32,
    pub is_dead: bool,
    pub is_exported: bool,
    pub signature: String,
}

const SYMBOL_BASICS_COLUMNS: &str = "s.id, s.file_id, s.name, s.qualified_name, s.kind, \
     s.line_start, s.line_end, COALESCE(s.is_dead, 0), COALESCE(s.is_exported, 0), \
     COALESCE(s.signature, '')";

fn row_to_basics(row: &rusqlite::Row<'_>) -> rusqlite::Result<SymbolBasics> {
    Ok(SymbolBasics {
        id: row.get(0)?,
        file_id: row.get(1)?,
        name: row.get(2)?,
        qualified_name: row.get(3)?,
        kind: row.get(4)?,
        line_start: row.get(5)?,
        line_end: row.get(6)?,
        is_dead: row.get(7)?,
        is_exported: row.get(8)?,
        signature: row.get(9)?,
    })
}

/// Load symbols by id (unknown ids are skipped), keyed by id.
pub fn symbols_by_ids(db: &Database, ids: &[i64]) -> anyhow::Result<HashMap<i64, SymbolBasics>> {
    let mut out = HashMap::new();
    for chunk in ids.chunks(ID_CHUNK) {
        let placeholders = vec!["?"; chunk.len()].join(",");
        let sql =
            format!("SELECT {SYMBOL_BASICS_COLUMNS} FROM symbols s WHERE s.id IN ({placeholders})");
        let mut stmt = db.conn().prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), row_to_basics)?;
        for row in rows {
            let sym = row?;
            out.insert(sym.id, sym);
        }
    }
    Ok(out)
}

/// All symbols of the given files, ordered by file then line.
pub fn symbols_in_files(db: &Database, file_ids: &[i64]) -> anyhow::Result<Vec<SymbolBasics>> {
    let mut out = Vec::new();
    for chunk in file_ids.chunks(ID_CHUNK) {
        let placeholders = vec!["?"; chunk.len()].join(",");
        let sql = format!(
            "SELECT {SYMBOL_BASICS_COLUMNS} FROM symbols s WHERE s.file_id IN ({placeholders})
             ORDER BY s.file_id, s.line_start, s.id"
        );
        let mut stmt = db.conn().prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), row_to_basics)?;
        for row in rows {
            out.push(row?);
        }
    }
    Ok(out)
}

/// Load one symbol by id.
pub fn symbol_basics(db: &Database, id: i64) -> anyhow::Result<Option<SymbolBasics>> {
    Ok(symbols_by_ids(db, &[id])?.remove(&id))
}
