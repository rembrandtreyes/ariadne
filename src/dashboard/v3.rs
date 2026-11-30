//! Dashboard v3 endpoints: `/api/files`, `/api/overview`,
//! `/api/architecture`, `/api/symbol`, `/api/blast_radius`, `/api/file`,
//! and `/api/module`.
//!
//! Shapes follow `docs/superpowers/specs/2026-11-30-dashboard-v3-api.md`:
//! every field is present, `null` when it does not apply. Each `build_*`
//! function holds the logic; the async handlers only parse parameters, open
//! the database, and map errors.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use axum::extract::State;
use axum::Json;
use petgraph::algo::kosaraju_scc;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

use crate::analysis::layers::{self, EdgeKind};
use crate::analysis::scope::{self, Scope, ScopeFilter, HOTSPOT_THRESHOLD};
use crate::dashboard::api::{log_query_failure, open_db, ApiError, ApiQuery, DbState};
use crate::dashboard::metrics::{
    self, ArchModule, FileMetrics, FileTable, MetricsMax, ModuleGraph, Snapshot,
};
use crate::db::{query, Database};
use crate::graph::CallGraph;
use crate::pipeline::metadata as meta;

/// Overview list sizes.
const OVERVIEW_HOTSPOTS: usize = 10;
const OVERVIEW_DEPENDED_ON: usize = 10;
/// Dead-code items listed in the overview (the counts are never capped).
const OVERVIEW_DEAD_ITEMS: usize = 200;
/// Blast radius depth used on the symbol page.
const SYMBOL_BLAST_DEPTH: u32 = 4;
const BLAST_DEFAULT_DEPTH: i64 = 4;
const BLAST_MAX_DEPTH: i64 = 6;
const BLAST_ITEM_CAP: usize = 600;
const MODULE_TOP_SYMBOLS: usize = 15;

fn parse_scope(value: Option<&str>) -> Result<ScopeFilter, ApiError> {
    ScopeFilter::from_query(value)
        .ok_or_else(|| ApiError::bad_request("`scope` must be `prod` or `all`."))
}

/// `?scope=prod|all` (default `prod`).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ScopeQuery {
    pub scope: Option<String>,
}

// ---------------------------------------------------------------------------
// /api/files
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FilesResponse {
    /// Sorted by path.
    pub files: Vec<FileMetrics>,
    pub max: MetricsMax,
    pub threshold: f64,
}

pub fn build_files(db: &Database, filter: ScopeFilter) -> anyhow::Result<FilesResponse> {
    let snap = Snapshot::load(db)?;
    Ok(FilesResponse {
        files: snap.metrics_in(filter),
        max: snap.max,
        threshold: HOTSPOT_THRESHOLD,
    })
}

pub async fn files_handler(
    State(db_path): State<DbState>,
    ApiQuery(q): ApiQuery<ScopeQuery>,
) -> Result<Json<FilesResponse>, ApiError> {
    let filter = parse_scope(q.scope.as_deref())?;
    let db = open_db(&db_path)?;
    let out =
        build_files(&db, filter).map_err(log_query_failure("Failed to load file metrics."))?;
    Ok(Json(out))
}

// ---------------------------------------------------------------------------
// /api/overview
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoInfo {
    pub name: Option<String>,
    pub root: Option<String>,
    pub last_indexed: Option<String>,
    pub index_duration_ms: Option<u64>,
    pub has_git: bool,
    /// Commits in the walked window (the most recent 500 at most).
    pub commits: Option<u64>,
    pub first_commit: Option<String>,
    pub last_commit: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OverviewStats {
    pub files: u64,
    pub symbols: u64,
    pub calls: u64,
    pub resolved_calls: u64,
    pub resolution_rate: f64,
    pub languages: Vec<String>,
    pub prod_files: u64,
    pub test_files: u64,
    pub fixture_files: u64,
    pub test_caller_share: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CycleMember {
    pub id: i64,
    pub name: String,
    pub qualified_name: String,
    pub file: String,
    pub line: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolCycle {
    pub symbols: Vec<CycleMember>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeadItem {
    pub id: i64,
    pub name: String,
    pub qualified_name: String,
    pub kind: String,
    pub file: String,
    pub line: u32,
    pub scope: Scope,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeadSummary {
    pub items: Vec<DeadItem>,
    pub prod: u64,
    pub test: u64,
    pub fixture: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DependedOn {
    pub id: i64,
    pub name: String,
    pub qualified_name: String,
    pub kind: String,
    pub file: String,
    pub line: u32,
    /// Cross-file call edges from production files.
    pub callers_prod: i64,
    /// Cross-file call edges from test files.
    pub callers_test: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthSummary {
    pub grade: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OverviewResponse {
    pub repo: RepoInfo,
    pub stats: OverviewStats,
    pub hotspots: Vec<FileMetrics>,
    pub hotspot_count: usize,
    pub threshold: f64,
    pub module_cycles: Vec<Vec<String>>,
    pub symbol_cycles: Vec<SymbolCycle>,
    pub dead: DeadSummary,
    pub most_depended_on: Vec<DependedOn>,
    pub health: HealthSummary,
}

fn metadata(db: &Database, key: &str) -> anyhow::Result<Option<String>> {
    db.get_metadata(key)
}

fn repo_info(db: &Database) -> anyhow::Result<RepoInfo> {
    let service: Option<(String, String)> = db
        .conn()
        .query_row(
            "SELECT name, repo_path FROM services ORDER BY id LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let commits = metadata(db, meta::GIT_COMMIT_COUNT)?.and_then(|v| v.parse::<u64>().ok());
    Ok(RepoInfo {
        name: service.as_ref().map(|(n, _)| n.clone()),
        root: service.map(|(_, r)| r),
        last_indexed: metadata(db, meta::LAST_INDEXED)?,
        index_duration_ms: metadata(db, meta::INDEX_DURATION_MS)?.and_then(|v| v.parse().ok()),
        has_git: commits.is_some(),
        commits,
        first_commit: metadata(db, meta::GIT_FIRST_COMMIT_DATE)?,
        last_commit: metadata(db, meta::GIT_LAST_COMMIT_DATE)?,
    })
}

fn overview_stats(
    db: &Database,
    snap: &Snapshot,
    filter: ScopeFilter,
) -> anyhow::Result<OverviewStats> {
    let count_scope = |s: Scope| snap.files.files.iter().filter(|f| f.scope == s).count() as u64;
    let languages: BTreeSet<String> = snap
        .files
        .files
        .iter()
        .filter(|f| filter.includes(f.scope))
        .map(|f| f.language.clone())
        .collect();
    let (prod_in, test_in) = snap
        .metrics
        .iter()
        .filter(|m| m.scope == Scope::Prod)
        .fold((0i64, 0i64), |(p, t), m| {
            (p + m.callers_prod, t + m.callers_test)
        });
    let test_caller_share = if prod_in + test_in > 0 {
        scope::round_to(test_in as f64 / (prod_in + test_in) as f64, 4)
    } else {
        0.0
    };
    Ok(OverviewStats {
        files: query::count_files(db)?,
        symbols: query::count_symbols(db)?,
        calls: query::count_calls(db)?,
        resolved_calls: query::count_resolved_calls(db)?,
        resolution_rate: scope::round_to(query::resolution_rate(db)?, 4),
        languages: languages.into_iter().collect(),
        prod_files: count_scope(Scope::Prod),
        test_files: count_scope(Scope::Test),
        fixture_files: count_scope(Scope::Fixture),
        test_caller_share,
    })
}

/// Symbol call cycles (SCCs of size > 1, the same detection as
/// `detect_circular_dependencies`) whose members are all in `filter`.
/// Members are sorted by qualified name, cycles by their member lists.
pub fn symbol_cycles(
    db: &Database,
    graph: &CallGraph,
    files: &FileTable,
    filter: ScopeFilter,
) -> anyhow::Result<Vec<SymbolCycle>> {
    let sccs: Vec<Vec<i64>> = kosaraju_scc(&graph.graph)
        .into_iter()
        .filter(|scc| scc.len() > 1)
        .map(|scc| scc.iter().map(|&idx| graph.graph[idx].id).collect())
        .collect();
    let all_ids: Vec<i64> = sccs.iter().flatten().copied().collect();
    let basics = metrics::symbols_by_ids(db, &all_ids)?;

    let mut cycles: Vec<SymbolCycle> = Vec::new();
    'cycles: for scc in sccs {
        let mut members = Vec::with_capacity(scc.len());
        for id in scc {
            let Some(sym) = basics.get(&id) else {
                continue 'cycles;
            };
            let Some(file) = files.file_by_id(sym.file_id) else {
                continue 'cycles;
            };
            if !filter.includes(file.scope) {
                continue 'cycles;
            }
            members.push(CycleMember {
                id,
                name: sym.name.clone(),
                qualified_name: sym.qualified_name.clone(),
                file: file.path.clone(),
                line: sym.line_start,
            });
        }
        members.sort_by(|a, b| {
            a.qualified_name
                .cmp(&b.qualified_name)
                .then_with(|| a.file.cmp(&b.file))
                .then(a.id.cmp(&b.id))
        });
        cycles.push(SymbolCycle { symbols: members });
    }
    let key = |c: &SymbolCycle| -> Vec<(String, i64)> {
        c.symbols
            .iter()
            .map(|m| (m.qualified_name.clone(), m.id))
            .collect()
    };
    cycles.sort_by_key(key);
    Ok(cycles)
}

fn dead_summary(
    db: &Database,
    files: &FileTable,
    filter: ScopeFilter,
) -> anyhow::Result<DeadSummary> {
    let mut stmt = db.conn().prepare(
        "SELECT s.id, s.name, s.qualified_name, s.kind, s.file_id, s.line_start
         FROM symbols s WHERE s.is_dead = 1 ORDER BY s.id",
    )?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, u32>(5)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let mut summary = DeadSummary {
        items: Vec::new(),
        prod: 0,
        test: 0,
        fixture: 0,
    };
    for (id, name, qualified_name, kind, file_id, line) in rows {
        let scope = files.scope(file_id);
        match scope {
            Scope::Prod => summary.prod += 1,
            Scope::Test => summary.test += 1,
            Scope::Fixture => summary.fixture += 1,
        }
        if filter.includes(scope) {
            summary.items.push(DeadItem {
                id,
                name,
                qualified_name,
                kind,
                file: files
                    .file_by_id(file_id)
                    .map(|f| f.path.clone())
                    .unwrap_or_default(),
                line,
                scope,
            });
        }
    }
    summary.items.sort_by(|a, b| {
        a.scope
            .cmp(&b.scope)
            .then_with(|| a.file.cmp(&b.file))
            .then(a.line.cmp(&b.line))
            .then(a.id.cmp(&b.id))
    });
    summary.items.truncate(OVERVIEW_DEAD_ITEMS);
    Ok(summary)
}

/// Top symbols by cross-file production callers (`scope=all`: production
/// plus test callers), among symbols in `filter`. Symbols with no such
/// callers are left out.
fn most_depended_on(
    db: &Database,
    snap: &Snapshot,
    filter: ScopeFilter,
    limit: usize,
) -> anyhow::Result<Vec<DependedOn>> {
    let mut counts: HashMap<i64, (i64, i64, i64)> = HashMap::new(); // (prod, test, file)
    for call in &snap.calls {
        if call.caller_file == call.callee_file {
            continue;
        }
        let entry = counts
            .entry(call.callee)
            .or_insert((0, 0, call.callee_file));
        match snap.files.scope(call.caller_file) {
            Scope::Prod => entry.0 += 1,
            Scope::Test => entry.1 += 1,
            Scope::Fixture => {}
        }
    }
    let mut ranked: Vec<(i64, i64, i64, i64)> = counts
        .into_iter()
        .filter(|(_, (_, _, file))| filter.includes(snap.files.scope(*file)))
        .map(|(id, (p, t, _))| {
            let key = match filter {
                ScopeFilter::Prod => p,
                ScopeFilter::All => p + t,
            };
            (key, id, p, t)
        })
        .filter(|(key, ..)| *key > 0)
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    ranked.truncate(limit);

    let ids: Vec<i64> = ranked.iter().map(|r| r.1).collect();
    let basics = metrics::symbols_by_ids(db, &ids)?;
    Ok(ranked
        .into_iter()
        .filter_map(|(_, id, p, t)| {
            let sym = basics.get(&id)?;
            Some(DependedOn {
                id,
                name: sym.name.clone(),
                qualified_name: sym.qualified_name.clone(),
                kind: sym.kind.clone(),
                file: snap
                    .files
                    .file_by_id(sym.file_id)
                    .map(|f| f.path.clone())
                    .unwrap_or_default(),
                line: sym.line_start,
                callers_prod: p,
                callers_test: t,
            })
        })
        .collect())
}

pub fn build_overview(db: &Database, filter: ScopeFilter) -> anyhow::Result<OverviewResponse> {
    let snap = Snapshot::load(db)?;
    let graph = query::build_call_graph(db, None)?;
    let modules = ModuleGraph::build(&snap);
    let health = crate::analysis::health::codebase_health(db, &graph);

    let hotspot_count = snap
        .metrics
        .iter()
        .filter(|m| filter.includes(m.scope) && m.risk >= HOTSPOT_THRESHOLD)
        .count();

    Ok(OverviewResponse {
        repo: repo_info(db)?,
        stats: overview_stats(db, &snap, filter)?,
        hotspots: snap.hotspots(filter, OVERVIEW_HOTSPOTS),
        hotspot_count,
        threshold: HOTSPOT_THRESHOLD,
        module_cycles: modules.layering.cycles.clone(),
        symbol_cycles: symbol_cycles(db, &graph, &snap.files, filter)?,
        dead: dead_summary(db, &snap.files, filter)?,
        most_depended_on: most_depended_on(db, &snap, filter, OVERVIEW_DEPENDED_ON)?,
        health: HealthSummary {
            grade: health.grade.to_string(),
            summary: health.summary,
        },
    })
}

pub async fn overview_handler(
    State(db_path): State<DbState>,
    ApiQuery(q): ApiQuery<ScopeQuery>,
) -> Result<Json<OverviewResponse>, ApiError> {
    let filter = parse_scope(q.scope.as_deref())?;
    let db = open_db(&db_path)?;
    let out =
        build_overview(&db, filter).map_err(log_query_failure("Failed to build overview."))?;
    Ok(Json(out))
}

// ---------------------------------------------------------------------------
// /api/architecture
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayerInfo {
    pub index: u32,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchEdge {
    pub from: String,
    pub to: String,
    pub calls: u64,
    pub kind: EdgeKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestEdge {
    pub to: String,
    pub calls: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchitectureResponse {
    /// Layers in use, top to bottom.
    pub layers: Vec<LayerInfo>,
    /// Production modules, top layer first, then by name.
    pub modules: Vec<ArchModule>,
    /// Every cross-module edge between production modules, by calls
    /// descending, then from/to.
    pub edges: Vec<ArchEdge>,
    /// Calls from test files into each production module (`scope=all`
    /// only), by calls descending.
    pub test_edges: Vec<TestEdge>,
}

pub fn build_architecture(
    db: &Database,
    filter: ScopeFilter,
) -> anyhow::Result<ArchitectureResponse> {
    let snap = Snapshot::load(db)?;
    let graph = ModuleGraph::build(&snap);
    let top = graph.layering.top_layer();
    let layers = graph
        .layering
        .layers_in_use()
        .into_iter()
        .map(|index| LayerInfo {
            index,
            name: layers::layer_name(index, top),
        })
        .collect();

    let mut edges: Vec<ArchEdge> = graph
        .edges
        .iter()
        .map(|((from, to), calls)| ArchEdge {
            from: from.clone(),
            to: to.clone(),
            calls: *calls,
            kind: graph.layering.edge_kind(from, to),
        })
        .collect();
    edges.sort_by(|a, b| {
        b.calls
            .cmp(&a.calls)
            .then_with(|| a.from.cmp(&b.from))
            .then_with(|| a.to.cmp(&b.to))
    });

    let mut test_edges: Vec<TestEdge> = match filter {
        ScopeFilter::Prod => Vec::new(),
        ScopeFilter::All => graph
            .test_in
            .iter()
            .map(|(to, calls)| TestEdge {
                to: to.clone(),
                calls: *calls,
            })
            .collect(),
    };
    test_edges.sort_by(|a, b| b.calls.cmp(&a.calls).then_with(|| a.to.cmp(&b.to)));

    Ok(ArchitectureResponse {
        layers,
        modules: metrics::arch_modules(&snap, &graph),
        edges,
        test_edges,
    })
}

pub async fn architecture_handler(
    State(db_path): State<DbState>,
    ApiQuery(q): ApiQuery<ScopeQuery>,
) -> Result<Json<ArchitectureResponse>, ApiError> {
    let filter = parse_scope(q.scope.as_deref())?;
    let db = open_db(&db_path)?;
    let out = build_architecture(&db, filter)
        .map_err(log_query_failure("Failed to build architecture."))?;
    Ok(Json(out))
}

// ---------------------------------------------------------------------------
// Blast radius (shared by /api/symbol and /api/blast_radius)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlastItem {
    pub id: i64,
    pub name: String,
    pub qualified_name: String,
    pub kind: String,
    pub file: String,
    pub depth: u32,
    pub scope: Scope,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DepthCount {
    pub depth: u32,
    pub total: usize,
    pub prod: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlastSummary {
    pub total: usize,
    pub prod: usize,
    /// Deepest level reached (0 when nothing depends on the symbol).
    pub max_depth: u32,
    pub by_depth: Vec<DepthCount>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlastResponse {
    pub total: usize,
    pub prod: usize,
    pub max_depth: u32,
    pub by_depth: Vec<DepthCount>,
    /// By depth, then scope (prod first), then file; at most 600.
    pub items: Vec<BlastItem>,
    pub truncated: bool,
}

/// Transitive callers of `id` up to `max_depth` hops, each at its
/// shortest-path depth (breadth-first over reverse call edges). Fixture
/// symbols are traversed but not reported.
pub fn blast_items(
    graph: &CallGraph,
    files: &FileTable,
    id: i64,
    max_depth: u32,
) -> Vec<BlastItem> {
    let Some(&start) = graph.symbol_index.get(&id) else {
        return Vec::new();
    };
    let mut visited: HashSet<usize> = HashSet::from([start.index()]);
    let mut queue: VecDeque<(usize, u32)> = VecDeque::from([(start.index(), 0)]);
    let mut items = Vec::new();
    while let Some((node, depth)) = queue.pop_front() {
        if depth >= max_depth {
            continue;
        }
        for caller in graph.callers_of(node) {
            if !visited.insert(caller) {
                continue;
            }
            queue.push_back((caller, depth + 1));
            let Some(sym) = graph.get_symbol(caller) else {
                continue;
            };
            let scope = files
                .by_path(&sym.file_path)
                .map(|f| f.scope)
                .unwrap_or(Scope::Fixture);
            if scope == Scope::Fixture {
                continue;
            }
            items.push(BlastItem {
                id: sym.id,
                name: sym.name.clone(),
                qualified_name: sym.qualified_name.clone(),
                kind: sym.kind.clone(),
                file: sym.file_path.clone(),
                depth: depth + 1,
                scope,
            });
        }
    }
    items.sort_by(|a, b| {
        a.depth
            .cmp(&b.depth)
            .then(a.scope.cmp(&b.scope))
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.qualified_name.cmp(&b.qualified_name))
            .then(a.id.cmp(&b.id))
    });
    items
}

pub fn summarize_blast(items: &[BlastItem]) -> BlastSummary {
    let mut by_depth: BTreeMap<u32, (usize, usize)> = BTreeMap::new();
    for item in items {
        let entry = by_depth.entry(item.depth).or_default();
        entry.0 += 1;
        if item.scope == Scope::Prod {
            entry.1 += 1;
        }
    }
    BlastSummary {
        total: items.len(),
        prod: items.iter().filter(|i| i.scope == Scope::Prod).count(),
        max_depth: by_depth.keys().next_back().copied().unwrap_or(0),
        by_depth: by_depth
            .into_iter()
            .map(|(depth, (total, prod))| DepthCount { depth, total, prod })
            .collect(),
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct BlastQuery {
    pub id: Option<i64>,
    /// 1..=6, default 4.
    pub depth: Option<i64>,
}

pub fn build_blast_radius(
    db: &Database,
    id: i64,
    depth: u32,
) -> anyhow::Result<Option<BlastResponse>> {
    if query::symbol_by_id(db, id)?.is_none() {
        return Ok(None);
    }
    let files = FileTable::load(db)?;
    let graph = query::build_call_graph(db, None)?;
    let mut items = blast_items(&graph, &files, id, depth);
    let summary = summarize_blast(&items);
    let truncated = items.len() > BLAST_ITEM_CAP;
    items.truncate(BLAST_ITEM_CAP);
    Ok(Some(BlastResponse {
        total: summary.total,
        prod: summary.prod,
        max_depth: summary.max_depth,
        by_depth: summary.by_depth,
        items,
        truncated,
    }))
}

pub async fn blast_radius_handler(
    State(db_path): State<DbState>,
    ApiQuery(q): ApiQuery<BlastQuery>,
) -> Result<Json<BlastResponse>, ApiError> {
    let id = q.id.ok_or_else(|| ApiError::bad_request("Missing `id`."))?;
    let depth = q
        .depth
        .unwrap_or(BLAST_DEFAULT_DEPTH)
        .clamp(1, BLAST_MAX_DEPTH) as u32;
    let db = open_db(&db_path)?;
    build_blast_radius(&db, id, depth)
        .map_err(log_query_failure("Failed to compute blast radius."))?
        .map(Json)
        .ok_or_else(|| ApiError::not_found("Symbol not found."))
}

// ---------------------------------------------------------------------------
// /api/symbol
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolDetail {
    pub id: i64,
    pub name: String,
    pub qualified_name: String,
    pub kind: String,
    pub file: String,
    pub absolute_path: String,
    pub line_start: u32,
    pub line_end: u32,
    pub signature: String,
    pub module: String,
    pub scope: Scope,
    pub language: String,
    pub is_dead: bool,
    pub is_exported: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolMetrics {
    /// Distinct production caller symbols, same-file callers included.
    pub callers_prod: i64,
    /// Distinct test caller symbols, same-file callers included.
    pub callers_test: i64,
    /// Distinct callees (fixtures excluded).
    pub callees: i64,
    pub commits: i64,
    pub authors: i64,
    pub last_modified: Option<String>,
    pub is_volatile: bool,
}

/// A directly connected symbol (caller or callee).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolRef {
    pub id: i64,
    pub name: String,
    pub qualified_name: String,
    pub kind: String,
    pub file: String,
    pub line: u32,
    pub module: String,
    pub scope: Scope,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolPage {
    pub symbol: SymbolDetail,
    pub description: String,
    pub metrics: SymbolMetrics,
    pub callers: Vec<SymbolRef>,
    pub callees: Vec<SymbolRef>,
    pub blast: BlastSummary,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SymbolQuery {
    pub id: Option<i64>,
}

/// Direct neighbours of `id` (`callers` or `callees`), resolved,
/// de-duplicated, self-calls and fixtures dropped; prod first, then file
/// and line.
fn direct_neighbours(
    db: &Database,
    files: &FileTable,
    id: i64,
    callers: bool,
) -> anyhow::Result<Vec<SymbolRef>> {
    let sql = if callers {
        "SELECT DISTINCT caller_symbol_id FROM calls
         WHERE callee_symbol_id = ?1 AND caller_symbol_id != ?1"
    } else {
        "SELECT DISTINCT callee_symbol_id FROM calls
         WHERE caller_symbol_id = ?1 AND callee_symbol_id IS NOT NULL AND callee_symbol_id != ?1"
    };
    let mut stmt = db.conn().prepare(sql)?;
    let ids = stmt
        .query_map([id], |row| row.get::<_, i64>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let basics = metrics::symbols_by_ids(db, &ids)?;
    let mut out: Vec<SymbolRef> = ids
        .iter()
        .filter_map(|nid| basics.get(nid))
        .filter_map(|sym| {
            let file = files.file_by_id(sym.file_id)?;
            (file.scope != Scope::Fixture).then(|| SymbolRef {
                id: sym.id,
                name: sym.name.clone(),
                qualified_name: sym.qualified_name.clone(),
                kind: sym.kind.clone(),
                file: file.path.clone(),
                line: sym.line_start,
                module: file.module.clone(),
                scope: file.scope,
            })
        })
        .collect();
    out.sort_by(|a, b| {
        a.scope
            .cmp(&b.scope)
            .then_with(|| a.file.cmp(&b.file))
            .then(a.line.cmp(&b.line))
            .then(a.id.cmp(&b.id))
    });
    Ok(out)
}

pub fn build_symbol_page(db: &Database, id: i64) -> anyhow::Result<Option<SymbolPage>> {
    let Some(sym) = metrics::symbol_basics(db, id)? else {
        return Ok(None);
    };
    let files = FileTable::load(db)?;
    let file = files
        .file_by_id(sym.file_id)
        .ok_or_else(|| anyhow::anyhow!("Symbol {id} has no file record"))?;

    let description = crate::dashboard::describe::describe_symbol(db, id)?.description;
    let callers = direct_neighbours(db, &files, id, true)?;
    let callees = direct_neighbours(db, &files, id, false)?;
    let history = query::get_symbol_history(db, id)?;
    let graph = query::build_call_graph(db, None)?;
    let blast = summarize_blast(&blast_items(&graph, &files, id, SYMBOL_BLAST_DEPTH));

    let metrics = SymbolMetrics {
        callers_prod: callers.iter().filter(|c| c.scope == Scope::Prod).count() as i64,
        callers_test: callers.iter().filter(|c| c.scope == Scope::Test).count() as i64,
        callees: callees.len() as i64,
        commits: history.as_ref().map_or(0, |h| h.modification_count as i64),
        authors: history.as_ref().map_or(0, |h| h.author_count as i64),
        last_modified: history
            .as_ref()
            .and_then(|h| h.last_modified_at)
            .map(meta::format_date_utc),
        is_volatile: history.as_ref().is_some_and(|h| h.is_volatile),
    };

    Ok(Some(SymbolPage {
        symbol: SymbolDetail {
            id: sym.id,
            name: sym.name,
            qualified_name: sym.qualified_name,
            kind: sym.kind,
            file: file.path.clone(),
            absolute_path: file.absolute_path.clone(),
            line_start: sym.line_start,
            line_end: sym.line_end,
            signature: sym.signature,
            module: file.module.clone(),
            scope: file.scope,
            language: file.language.clone(),
            is_dead: sym.is_dead,
            is_exported: sym.is_exported,
        },
        description,
        metrics,
        callers,
        callees,
        blast,
    }))
}

pub async fn symbol_handler(
    State(db_path): State<DbState>,
    ApiQuery(q): ApiQuery<SymbolQuery>,
) -> Result<Json<SymbolPage>, ApiError> {
    let id = q.id.ok_or_else(|| ApiError::bad_request("Missing `id`."))?;
    let db = open_db(&db_path)?;
    build_symbol_page(&db, id)
        .map_err(log_query_failure("Failed to build symbol page."))?
        .map(Json)
        .ok_or_else(|| ApiError::not_found("Symbol not found."))
}

// ---------------------------------------------------------------------------
// /api/file
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileSymbol {
    pub id: i64,
    pub name: String,
    pub qualified_name: String,
    pub kind: String,
    pub line_start: u32,
    pub line_end: u32,
    /// Distinct production caller symbols (as `/api/symbol` metrics).
    pub callers_prod: i64,
    /// Distinct test caller symbols (as `/api/symbol` metrics).
    pub callers_test: i64,
    pub is_dead: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FilePage {
    pub file: FileMetrics,
    /// Sorted by `line_start`.
    pub symbols: Vec<FileSymbol>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct FileQuery {
    pub path: Option<String>,
}

/// File page for a repo-relative path. Fixture files are allowed here.
pub fn build_file_page(db: &Database, path: &str) -> anyhow::Result<Option<FilePage>> {
    let path = path.strip_prefix("./").unwrap_or(path);
    let snap = Snapshot::load(db)?;
    let Some(file) = snap.files.by_path(path) else {
        return Ok(None);
    };
    let Some(file_metrics) = snap.metrics_for(file.id).cloned() else {
        return Ok(None);
    };
    let symbols = metrics::symbols_in_files(db, &[file.id])?;
    let ids: Vec<i64> = symbols.iter().map(|s| s.id).collect();
    let counts = metrics::distinct_caller_counts(db, &snap.files, &ids)?;
    let mut symbols: Vec<FileSymbol> = symbols
        .into_iter()
        .map(|s| {
            let c = counts.get(&s.id).copied().unwrap_or_default();
            FileSymbol {
                id: s.id,
                name: s.name,
                qualified_name: s.qualified_name,
                kind: s.kind,
                line_start: s.line_start,
                line_end: s.line_end,
                callers_prod: c.prod,
                callers_test: c.test,
                is_dead: s.is_dead,
            }
        })
        .collect();
    symbols.sort_by(|a, b| a.line_start.cmp(&b.line_start).then(a.id.cmp(&b.id)));
    Ok(Some(FilePage {
        file: file_metrics,
        symbols,
    }))
}

pub async fn file_handler(
    State(db_path): State<DbState>,
    ApiQuery(q): ApiQuery<FileQuery>,
) -> Result<Json<FilePage>, ApiError> {
    let path = q
        .path
        .filter(|p| !p.is_empty())
        .ok_or_else(|| ApiError::bad_request("Missing `path`."))?;
    let db = open_db(&db_path)?;
    build_file_page(&db, &path)
        .map_err(log_query_failure("Failed to build file page."))?
        .map(Json)
        .ok_or_else(|| ApiError::not_found("File not found."))
}

// ---------------------------------------------------------------------------
// /api/module
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleSymbol {
    pub id: i64,
    pub name: String,
    pub qualified_name: String,
    pub kind: String,
    pub file: String,
    pub line: u32,
    /// Distinct production caller symbols (as `/api/symbol` metrics).
    pub callers_prod: i64,
    /// Distinct test caller symbols (as `/api/symbol` metrics).
    pub callers_test: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleCalls {
    pub module: String,
    pub calls: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModulePage {
    pub module: ArchModule,
    /// Sorted by risk descending, then path.
    pub files: Vec<FileMetrics>,
    pub top_symbols: Vec<ModuleSymbol>,
    pub uses: Vec<ModuleCalls>,
    pub used_by: Vec<ModuleCalls>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ModuleQuery {
    pub name: Option<String>,
    pub scope: Option<String>,
}

fn sorted_calls(map: BTreeMap<String, u64>) -> Vec<ModuleCalls> {
    let mut out: Vec<ModuleCalls> = map
        .into_iter()
        .map(|(module, calls)| ModuleCalls { module, calls })
        .collect();
    out.sort_by(|a, b| b.calls.cmp(&a.calls).then_with(|| a.module.cmp(&b.module)));
    out
}

/// Module page. A production module returns its architecture entry; with
/// `scope=all`, a module holding only test files (e.g. `tests`) returns a
/// minimal equivalent. `None` when the module has no files in scope.
pub fn build_module_page(
    db: &Database,
    name: &str,
    filter: ScopeFilter,
) -> anyhow::Result<Option<ModulePage>> {
    let snap = Snapshot::load(db)?;
    let in_scope: Vec<usize> = snap
        .files
        .files
        .iter()
        .enumerate()
        .filter(|(_, f)| f.module == name && filter.includes(f.scope))
        .map(|(i, _)| i)
        .collect();
    if in_scope.is_empty() {
        return Ok(None);
    }

    let graph = ModuleGraph::build(&snap);
    let module = if graph.is_prod_module(name) {
        metrics::arch_module(&snap, &graph, name)
    } else {
        metrics::minimal_module(&snap, name)
    };

    let mut files: Vec<FileMetrics> = in_scope.iter().map(|&i| snap.metrics[i].clone()).collect();
    metrics::sort_by_risk(&mut files);

    let file_ids: Vec<i64> = in_scope.iter().map(|&i| snap.files.files[i].id).collect();
    let symbols = metrics::symbols_in_files(db, &file_ids)?;
    let ids: Vec<i64> = symbols.iter().map(|s| s.id).collect();
    let counts = metrics::distinct_caller_counts(db, &snap.files, &ids)?;
    let mut top_symbols: Vec<ModuleSymbol> = symbols
        .into_iter()
        .map(|s| {
            let c = counts.get(&s.id).copied().unwrap_or_default();
            ModuleSymbol {
                id: s.id,
                file: snap
                    .files
                    .file_by_id(s.file_id)
                    .map(|f| f.path.clone())
                    .unwrap_or_default(),
                name: s.name,
                qualified_name: s.qualified_name,
                kind: s.kind,
                line: s.line_start,
                callers_prod: c.prod,
                callers_test: c.test,
            }
        })
        .collect();
    top_symbols.sort_by(|a, b| {
        b.callers_prod
            .cmp(&a.callers_prod)
            .then(b.callers_test.cmp(&a.callers_test))
            .then_with(|| a.qualified_name.cmp(&b.qualified_name))
            .then(a.id.cmp(&b.id))
    });
    top_symbols.truncate(MODULE_TOP_SYMBOLS);

    let mut uses: BTreeMap<String, u64> = BTreeMap::new();
    let mut used_by: BTreeMap<String, u64> = BTreeMap::new();
    for call in &snap.calls {
        let (Some(from), Some(to)) = (
            snap.files.file_by_id(call.caller_file),
            snap.files.file_by_id(call.callee_file),
        ) else {
            continue;
        };
        if from.module == to.module || !filter.includes(from.scope) || !filter.includes(to.scope) {
            continue;
        }
        if from.module == name {
            *uses.entry(to.module.clone()).or_insert(0) += 1;
        } else if to.module == name {
            *used_by.entry(from.module.clone()).or_insert(0) += 1;
        }
    }

    Ok(Some(ModulePage {
        module,
        files,
        top_symbols,
        uses: sorted_calls(uses),
        used_by: sorted_calls(used_by),
    }))
}

pub async fn module_handler(
    State(db_path): State<DbState>,
    ApiQuery(q): ApiQuery<ModuleQuery>,
) -> Result<Json<ModulePage>, ApiError> {
    let filter = parse_scope(q.scope.as_deref())?;
    let name = q
        .name
        .filter(|n| !n.is_empty())
        .ok_or_else(|| ApiError::bad_request("Missing `name`."))?;
    let db = open_db(&db_path)?;
    build_module_page(&db, &name, filter)
        .map_err(log_query_failure("Failed to build module page."))?
        .map(Json)
        .ok_or_else(|| ApiError::not_found("Module not found."))
}
