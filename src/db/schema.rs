use rusqlite::Connection;

const SCHEMA_SQL: &str = "
-- Services table
CREATE TABLE IF NOT EXISTS services (
    id INTEGER PRIMARY KEY,
    name TEXT UNIQUE NOT NULL,
    type TEXT NOT NULL DEFAULT 'microservice',
    repo_path TEXT NOT NULL,
    base_url TEXT DEFAULT '',
    primary_language TEXT DEFAULT '',
    last_indexed REAL
);

-- Files table
CREATE TABLE IF NOT EXISTS files (
    id INTEGER PRIMARY KEY,
    service_id INTEGER NOT NULL REFERENCES services(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    absolute_path TEXT UNIQUE NOT NULL,
    language TEXT NOT NULL,
    last_modified REAL NOT NULL,
    last_indexed REAL NOT NULL,
    community_id INTEGER,
    parse_error_count INTEGER NOT NULL DEFAULT 0,
    -- Line of the first syntax error, when there is one.
    parse_error_line INTEGER
);

-- Symbols table
CREATE TABLE IF NOT EXISTS symbols (
    id INTEGER PRIMARY KEY,
    file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    qualified_name TEXT NOT NULL,
    kind TEXT NOT NULL,
    line_start INTEGER NOT NULL,
    line_end INTEGER NOT NULL,
    parent_symbol_id INTEGER REFERENCES symbols(id) ON DELETE CASCADE,
    is_exported BOOLEAN DEFAULT FALSE,
    is_entry_point BOOLEAN DEFAULT FALSE,
    is_dead BOOLEAN DEFAULT FALSE,
    is_test BOOLEAN DEFAULT FALSE,
    decorators TEXT DEFAULT '',
    signature TEXT DEFAULT '',
    community_id INTEGER,
    -- Position of the symbol in its file's parse output.
    ordinal INTEGER,
    -- Type-level facts stated by the declaration (JSON), read by the resolver.
    facts TEXT
);

-- Imports table
CREATE TABLE IF NOT EXISTS imports (
    id INTEGER PRIMARY KEY,
    file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    imported_name TEXT NOT NULL,
    module_path TEXT NOT NULL,
    resolved_file_id INTEGER REFERENCES files(id) ON DELETE SET NULL,
    resolved_symbol_id INTEGER REFERENCES symbols(id) ON DELETE SET NULL,
    line INTEGER NOT NULL,
    is_external BOOLEAN DEFAULT FALSE,
    original_name TEXT,
    -- How the module is loaded (`ImportKind::as_str`): JavaScript and
    -- TypeScript tell a named import from a namespace one, a re-export, a
    -- `require`, an `import()` or a test's mock of the module.
    kind TEXT NOT NULL DEFAULT 'named',
    -- The repository path of a file the import names that is not indexed
    -- (an import of ./en.json), when it exists.
    resolved_path TEXT
);

-- Calls table
CREATE TABLE IF NOT EXISTS calls (
    id INTEGER PRIMARY KEY,
    caller_symbol_id INTEGER NOT NULL REFERENCES symbols(id) ON DELETE CASCADE,
    callee_symbol_id INTEGER REFERENCES symbols(id) ON DELETE SET NULL,
    callee_name TEXT NOT NULL,
    file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    line INTEGER NOT NULL,
    confidence REAL NOT NULL DEFAULT 0.5,
    resolution TEXT NOT NULL DEFAULT 'unresolved',
    -- What the parser saw at the call site.
    col INTEGER,
    form TEXT NOT NULL DEFAULT 'free',
    qualifier TEXT,
    receiver TEXT,
    receiver_type TEXT,
    module TEXT,
    arg_count INTEGER,
    -- Why the resolver linked the call, or why it did not.
    evidence TEXT,
    -- How many definitions were still possible when the resolver decided.
    candidate_count INTEGER,
    -- Symbol ids of those definitions when the call is ambiguous, or the
    -- definitions it links to when it may run any of several (JSON).
    candidates TEXT,
    -- A call that may run any of several definitions (`receiver_union`) is
    -- one row per definition. The call site's own row has NULL here; each
    -- further row holds the id of that row.
    site_id INTEGER
);

-- Per-file facts the resolver reads: fields, scope bindings, heritage (JSON).
CREATE TABLE IF NOT EXISTS file_facts (
    file_id INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
    fields TEXT NOT NULL DEFAULT '[]',
    bindings TEXT NOT NULL DEFAULT '[]',
    heritage TEXT NOT NULL DEFAULT '[]',
    -- Macro definitions that generate functions, and item-level invocations.
    macros TEXT NOT NULL DEFAULT '{}'
);

-- Heritage table
CREATE TABLE IF NOT EXISTS heritage (
    id INTEGER PRIMARY KEY,
    child_symbol_id INTEGER NOT NULL REFERENCES symbols(id) ON DELETE CASCADE,
    parent_name TEXT NOT NULL,
    parent_symbol_id INTEGER REFERENCES symbols(id) ON DELETE SET NULL,
    kind TEXT NOT NULL DEFAULT 'extends'
);

-- Git coupling table
CREATE TABLE IF NOT EXISTS coupling (
    id INTEGER PRIMARY KEY,
    file_a_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    file_b_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    co_changes INTEGER NOT NULL,
    strength REAL NOT NULL,
    UNIQUE(file_a_id, file_b_id)
);

-- Execution flows
CREATE TABLE IF NOT EXISTS flows (
    id INTEGER PRIMARY KEY,
    entry_symbol_id INTEGER NOT NULL REFERENCES symbols(id) ON DELETE CASCADE,
    name TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS flow_steps (
    id INTEGER PRIMARY KEY,
    flow_id INTEGER NOT NULL REFERENCES flows(id) ON DELETE CASCADE,
    symbol_id INTEGER NOT NULL REFERENCES symbols(id) ON DELETE CASCADE,
    step_order INTEGER NOT NULL,
    depth INTEGER NOT NULL
);

-- API boundary tables
CREATE TABLE IF NOT EXISTS api_endpoints (
    id INTEGER PRIMARY KEY,
    service_id INTEGER NOT NULL REFERENCES services(id) ON DELETE CASCADE,
    handler_symbol_id INTEGER REFERENCES symbols(id) ON DELETE SET NULL,
    method TEXT NOT NULL,
    path_pattern TEXT NOT NULL,
    protocol TEXT NOT NULL DEFAULT 'http',
    file_id INTEGER REFERENCES files(id) ON DELETE CASCADE,
    line INTEGER,
    schema_source TEXT,
    UNIQUE(service_id, method, path_pattern, protocol)
);

CREATE TABLE IF NOT EXISTS api_calls (
    id INTEGER PRIMARY KEY,
    service_id INTEGER NOT NULL REFERENCES services(id) ON DELETE CASCADE,
    caller_symbol_id INTEGER REFERENCES symbols(id) ON DELETE SET NULL,
    method TEXT NOT NULL,
    url_pattern TEXT NOT NULL,
    protocol TEXT NOT NULL DEFAULT 'http',
    file_id INTEGER REFERENCES files(id) ON DELETE CASCADE,
    line INTEGER,
    is_dynamic BOOLEAN DEFAULT FALSE,
    resolved_endpoint_id INTEGER REFERENCES api_endpoints(id) ON DELETE SET NULL,
    resolved_service_id INTEGER REFERENCES services(id) ON DELETE SET NULL
);

CREATE TABLE IF NOT EXISTS service_edges (
    id INTEGER PRIMARY KEY,
    from_service_id INTEGER NOT NULL REFERENCES services(id) ON DELETE CASCADE,
    to_service_id INTEGER NOT NULL REFERENCES services(id) ON DELETE CASCADE,
    protocol TEXT NOT NULL DEFAULT 'http',
    call_count INTEGER NOT NULL DEFAULT 0,
    confidence REAL NOT NULL DEFAULT 0.5,
    UNIQUE(from_service_id, to_service_id, protocol)
);

-- Communities
CREATE TABLE IF NOT EXISTS communities (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    symbol_count INTEGER NOT NULL,
    internal_edges INTEGER NOT NULL,
    external_edges INTEGER NOT NULL,
    modularity REAL NOT NULL
);

-- Architectural rules
CREATE TABLE IF NOT EXISTS rule_violations (
    id INTEGER PRIMARY KEY,
    rule_name TEXT NOT NULL,
    from_file_id INTEGER REFERENCES files(id),
    to_file_id INTEGER REFERENCES files(id),
    from_symbol TEXT,
    to_symbol TEXT,
    line INTEGER,
    severity TEXT NOT NULL DEFAULT 'error'
);

-- Symbol temporal history (git blame aggregated per symbol)
CREATE TABLE IF NOT EXISTS symbol_history (
    id INTEGER PRIMARY KEY,
    symbol_id INTEGER NOT NULL UNIQUE REFERENCES symbols(id) ON DELETE CASCADE,
    created_at INTEGER,
    last_modified_at INTEGER,
    modification_count INTEGER NOT NULL DEFAULT 0,
    author_count INTEGER NOT NULL DEFAULT 0,
    is_volatile BOOLEAN NOT NULL DEFAULT FALSE
);

-- Metadata key-value store
CREATE TABLE IF NOT EXISTS metadata (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

-- All indexes
CREATE INDEX IF NOT EXISTS idx_files_service ON files(service_id);
CREATE INDEX IF NOT EXISTS idx_files_path ON files(absolute_path);
CREATE INDEX IF NOT EXISTS idx_files_community ON files(community_id);
CREATE INDEX IF NOT EXISTS idx_symbols_name ON symbols(name);
CREATE INDEX IF NOT EXISTS idx_symbols_qualified ON symbols(qualified_name);
CREATE INDEX IF NOT EXISTS idx_symbols_file ON symbols(file_id);
CREATE INDEX IF NOT EXISTS idx_symbols_dead ON symbols(is_dead) WHERE is_dead = 1;
CREATE INDEX IF NOT EXISTS idx_symbols_test ON symbols(is_test) WHERE is_test = 1;
CREATE INDEX IF NOT EXISTS idx_symbols_community ON symbols(community_id);
CREATE INDEX IF NOT EXISTS idx_imports_file ON imports(file_id);
CREATE INDEX IF NOT EXISTS idx_imports_resolved ON imports(resolved_symbol_id);
CREATE INDEX IF NOT EXISTS idx_calls_caller ON calls(caller_symbol_id);
CREATE INDEX IF NOT EXISTS idx_calls_callee ON calls(callee_symbol_id);
CREATE INDEX IF NOT EXISTS idx_calls_resolution ON calls(resolution);
CREATE INDEX IF NOT EXISTS idx_calls_file ON calls(file_id);
CREATE INDEX IF NOT EXISTS idx_heritage_child ON heritage(child_symbol_id);
CREATE INDEX IF NOT EXISTS idx_heritage_parent ON heritage(parent_symbol_id);
CREATE INDEX IF NOT EXISTS idx_coupling_a ON coupling(file_a_id);
CREATE INDEX IF NOT EXISTS idx_coupling_b ON coupling(file_b_id);
CREATE INDEX IF NOT EXISTS idx_api_endpoints_service ON api_endpoints(service_id);
CREATE INDEX IF NOT EXISTS idx_api_endpoints_path ON api_endpoints(path_pattern);
CREATE INDEX IF NOT EXISTS idx_api_calls_service ON api_calls(service_id);
CREATE INDEX IF NOT EXISTS idx_service_edges_from ON service_edges(from_service_id);
CREATE INDEX IF NOT EXISTS idx_service_edges_to ON service_edges(to_service_id);
CREATE INDEX IF NOT EXISTS idx_symbol_history_symbol ON symbol_history(symbol_id);
CREATE INDEX IF NOT EXISTS idx_symbol_history_volatile ON symbol_history(is_volatile) WHERE is_volatile = 1;
CREATE INDEX IF NOT EXISTS idx_files_relative_path ON files(path);
-- One per foreign-key column not covered above: without it, deleting a
-- parent row scans the whole child table.
CREATE INDEX IF NOT EXISTS idx_symbols_parent ON symbols(parent_symbol_id);
CREATE INDEX IF NOT EXISTS idx_imports_resolved_file ON imports(resolved_file_id);
CREATE INDEX IF NOT EXISTS idx_flows_entry ON flows(entry_symbol_id);
CREATE INDEX IF NOT EXISTS idx_flow_steps_symbol ON flow_steps(symbol_id);
CREATE INDEX IF NOT EXISTS idx_flow_steps_flow ON flow_steps(flow_id);
CREATE INDEX IF NOT EXISTS idx_api_endpoints_file ON api_endpoints(file_id);
CREATE INDEX IF NOT EXISTS idx_api_endpoints_handler ON api_endpoints(handler_symbol_id);
CREATE INDEX IF NOT EXISTS idx_api_calls_resolved_service ON api_calls(resolved_service_id);
CREATE INDEX IF NOT EXISTS idx_api_calls_resolved_endpoint ON api_calls(resolved_endpoint_id);
CREATE INDEX IF NOT EXISTS idx_api_calls_file ON api_calls(file_id);
CREATE INDEX IF NOT EXISTS idx_api_calls_caller ON api_calls(caller_symbol_id);
CREATE INDEX IF NOT EXISTS idx_rule_violations_from ON rule_violations(from_file_id);
CREATE INDEX IF NOT EXISTS idx_rule_violations_to ON rule_violations(to_file_id);
";

/// Create all schema tables and indexes.
pub fn create_tables(conn: &Connection) -> anyhow::Result<()> {
    conn.execute_batch(SCHEMA_SQL)?;

    // files.parse_error_count postdates shipped databases. CREATE TABLE IF NOT
    // EXISTS skips existing tables, so bring older DBs forward here — this runs
    // on every open, covering CLI, MCP, LSP, and dashboard alike.
    let has_parse_error_count: bool = conn.query_row(
        "SELECT COUNT(*) > 0 FROM pragma_table_info('files') WHERE name = 'parse_error_count'",
        [],
        |row| row.get(0),
    )?;
    if !has_parse_error_count {
        conn.execute(
            "ALTER TABLE files ADD COLUMN parse_error_count INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }

    // files.parse_error_line postdates shipped databases; rows written
    // before it keep NULL until the file is indexed again.
    let has_parse_error_line: bool = conn.query_row(
        "SELECT COUNT(*) > 0 FROM pragma_table_info('files') WHERE name = 'parse_error_line'",
        [],
        |row| row.get(0),
    )?;
    if !has_parse_error_line {
        conn.execute("ALTER TABLE files ADD COLUMN parse_error_line INTEGER", [])?;
    }

    // imports.original_name postdates shipped databases (renamed-import
    // support: `import { helper as h }` stores local binding + original name).
    let has_original_name: bool = conn.query_row(
        "SELECT COUNT(*) > 0 FROM pragma_table_info('imports') WHERE name = 'original_name'",
        [],
        |row| row.get(0),
    )?;
    if !has_original_name {
        conn.execute("ALTER TABLE imports ADD COLUMN original_name TEXT", [])?;
    }

    // Call-site and resolver columns postdate shipped databases. Rows written
    // before them keep NULLs until the next `ariadne index`.
    add_missing_columns(
        conn,
        "calls",
        &[
            ("col", "INTEGER"),
            ("form", "TEXT NOT NULL DEFAULT 'free'"),
            ("qualifier", "TEXT"),
            ("receiver", "TEXT"),
            ("receiver_type", "TEXT"),
            ("module", "TEXT"),
            ("arg_count", "INTEGER"),
            ("evidence", "TEXT"),
            ("candidate_count", "INTEGER"),
            ("candidates", "TEXT"),
            ("site_id", "INTEGER"),
        ],
    )?;
    add_missing_columns(
        conn,
        "symbols",
        &[("ordinal", "INTEGER"), ("facts", "TEXT")],
    )?;
    add_missing_columns(
        conn,
        "imports",
        &[
            ("kind", "TEXT NOT NULL DEFAULT 'named'"),
            ("resolved_path", "TEXT"),
        ],
    )?;

    // FTS5 virtual table for hybrid search
    let fts_exists: bool = conn.query_row(
        "SELECT COUNT(*) > 0 FROM sqlite_master WHERE type='table' AND name='symbols_fts'",
        [],
        |row| row.get(0),
    )?;
    if !fts_exists {
        conn.execute_batch(
            "CREATE VIRTUAL TABLE symbols_fts USING fts5(
                name, qualified_name, signature,
                content=symbols, content_rowid=id
            );",
        )?;
    }

    Ok(())
}

/// Add columns that a database created by an older build lacks.
fn add_missing_columns(
    conn: &Connection,
    table: &str,
    columns: &[(&str, &str)],
) -> anyhow::Result<()> {
    let mut stmt = conn.prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))?;
    let existing: Vec<String> = stmt
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    for (name, definition) in columns {
        if !existing.iter().any(|e| e == name) {
            conn.execute(
                &format!("ALTER TABLE {table} ADD COLUMN {name} {definition}"),
                [],
            )?;
        }
    }
    Ok(())
}
