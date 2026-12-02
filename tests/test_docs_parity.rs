//! Documentation parity tests — keep docs from drifting out of sync with code.
//!
//! Background: prior ProductForge runs repeatedly caught README/docstrings
//! that advertised the wrong MCP tool count (README said 10 tools, reality
//! was 31). These tests convert those lies into cargo-enforced invariants:
//! if someone adds tool #32 without updating the README and the lib.rs
//! docstring, `cargo test` fails loudly.
//!
//! Kept as integration tests (not unit) so they run against the shipped
//! source tree, not in-crate fixtures.

use std::fs;
use std::path::PathBuf;

/// Tools of the legacy profile (`ariadne serve --tools legacy`). Guarded
/// against the code by `test_list_tools_returns_full_surface` in
/// `tests/test_mcp_tools.rs`.
const EXPECTED_TOOL_COUNT: usize = 32;

/// The tools a server lists by default, read from the server itself, so
/// the documents below are checked against the code and not a copy of it.
fn default_tool_names() -> Vec<String> {
    let db = ariadne::db::Database::open_in_memory().expect("in-memory db");
    let service = ariadne::mcp::tools::AriadneService::new(db);
    ariadne::mcp::AriadneServer::new(service, ariadne::mcp::ToolProfile::Default)
        .tools()
        .iter()
        .map(|tool| tool.name.to_string())
        .collect()
}

/// A count in words, as prose writes small numbers.
fn in_words(n: usize) -> &'static str {
    ["zero", "one", "two", "three", "four", "five"]
        .get(n)
        .copied()
        .unwrap_or("many")
}

/// Timed pipeline phases (discovery runs untimed before the transaction).
/// Guarded against executed truth by `test_pipeline_phase_count_matches_docs`.
const EXPECTED_PHASE_COUNT: usize = 15;

/// Every currently-shipped MCP↔REST mirror route. Shared by the CHANGELOG and
/// README invariants below so the docs cannot drift apart from each other.
/// When a new REST route ships, add it here and update both docs (plus
/// AGENT-GUIDE) in the same commit.
const REST_MIRRORS: &[&str] = &[
    "/api/entry_points",
    "/api/complexity_hotspots",
    "/api/god_objects",
    "/api/dependency_path",
    "/api/propose_edit_plan",
];

fn read_repo_file(relative: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(relative);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("failed to read {}: {}", path.display(), e))
}

#[test]
fn test_readme_mcp_table_matches_tool_count() {
    let readme = read_repo_file("README.md");
    let start = readme
        .find("### Available MCP Tools")
        .expect("README should contain '### Available MCP Tools' heading");
    let section = &readme[start..];
    // Take until the next top-level or second-level heading
    let end = section[4..]
        .find("\n## ")
        .or_else(|| section[4..].find("\n### "))
        .map(|i| i + 4)
        .unwrap_or(section.len());
    let table_section = &section[..end];

    // One row per default tool, in the order the server lists them.
    let rows: Vec<String> = table_section
        .lines()
        .filter(|line| line.starts_with("| `") && line.contains("` |"))
        .filter_map(|line| line.split('`').nth(1).map(str::to_string))
        .collect();
    assert_eq!(
        rows,
        default_tool_names(),
        "README 'Available MCP Tools' table should have one row per default tool"
    );
    assert!(
        table_section.contains(&format!("lists {} tools", in_words(rows.len()))),
        "the section should say how many tools the server lists"
    );
    // The earlier tools are still shipped: say how many and how to get them.
    assert!(
        table_section.contains(&format!("{EXPECTED_TOOL_COUNT} single-purpose tools"))
            && table_section.contains("--tools legacy"),
        "README should say the {EXPECTED_TOOL_COUNT} earlier tools are behind `--tools legacy`"
    );
}

#[test]
fn test_lib_rs_docstring_has_correct_tool_count() {
    let lib_rs = read_repo_file("src/lib.rs");
    let expected = format!(
        "({} default tools; {} legacy tools behind `--tools legacy`)",
        default_tool_names().len(),
        EXPECTED_TOOL_COUNT
    );
    assert!(
        lib_rs.contains(&expected),
        "src/lib.rs docstring should contain literal `{}` — it drifts when \
         tools are added without updating the module doc comment",
        expected
    );
}

#[test]
fn test_agent_guide_exists_and_nonempty() {
    let guide = read_repo_file("docs/AGENT-GUIDE.md");
    assert!(
        guide.len() > 1000,
        "docs/AGENT-GUIDE.md should be > 1000 bytes (found: {})",
        guide.len()
    );
    // The guide must reference the onboarding triad so agents hitting it get
    // the happy path immediately, not a generic tool list.
    for onboarding_tool in ["get_entry_points", "get_god_objects", "blast_radius"] {
        assert!(
            guide.contains(onboarding_tool),
            "AGENT-GUIDE.md should reference `{}` in the onboarding decision tree",
            onboarding_tool
        );
    }
}

/// What the notes say of the release that ships what is on this branch:
/// the `[Unreleased]` section and the newest release's together. What
/// shipped before is in the newest release's notes; what is new since must
/// be in `[Unreleased]`, since the older notes cannot name it.
fn current_release_notes(changelog: &str) -> String {
    let start = changelog
        .find("## [Unreleased]")
        .expect("CHANGELOG should contain '## [Unreleased]' section");
    let section = |from: usize| -> (&str, usize) {
        let rest = &changelog[from..];
        let end = rest[3..].find("\n## ").map(|i| i + 3).unwrap_or(rest.len());
        (&rest[..end], from + end)
    };
    let (unreleased, next) = section(start);
    if next >= changelog.len() {
        return unreleased.to_string();
    }
    format!("{unreleased}\n{}", section(next + 1).0)
}

#[test]
fn test_changelog_unreleased_mentions_current_tool_count() {
    // CHANGELOG.md is the third count-bearing doc on the front door (after
    // README and lib.rs docstring). When tools ship without a CHANGELOG bump,
    // the next release notes go out as a shipped lie. This test asserts the
    // [Unreleased] section names the current EXPECTED_TOOL_COUNT either as a
    // running total or as a `(N tools)` parenthetical.
    let changelog = read_repo_file("CHANGELOG.md");
    let unreleased = current_release_notes(&changelog);

    for tool in default_tool_names() {
        assert!(
            unreleased.contains(&format!("`{tool}`")),
            "CHANGELOG.md [Unreleased] should name the default tool `{tool}`"
        );
    }
    assert!(
        unreleased.contains("--tools legacy"),
        "CHANGELOG.md [Unreleased] should say how to get the earlier tools"
    );

    let total_now = format!("total now {}", EXPECTED_TOOL_COUNT);
    let parenthetical = format!("({} tools)", EXPECTED_TOOL_COUNT);
    let total_of = format!("total of {}", EXPECTED_TOOL_COUNT);

    assert!(
        unreleased.contains(&total_now)
            || unreleased.contains(&parenthetical)
            || unreleased.contains(&total_of),
        "CHANGELOG.md [Unreleased] should reference the current tool count \
         ({}) — expected one of `{}`, `{}`, or `{}`. Update CHANGELOG when \
         shipping new MCP tools so release notes don't go out as a shipped lie.",
        EXPECTED_TOOL_COUNT,
        total_now,
        parenthetical,
        total_of
    );
}

#[test]
fn test_changelog_unreleased_documents_recent_features() {
    // Every shipped MCP tool must appear in the [Unreleased] section before
    // the next release. This test asserts the most recent tools (those most
    // likely to be missed in a CHANGELOG bump) are documented. When this test
    // fails, add the tool to CHANGELOG.md [Unreleased]/Added in the same
    // commit that ships the tool.
    let changelog = read_repo_file("CHANGELOG.md");
    let unreleased = current_release_notes(&changelog);

    // Recent shipped MCP tools (verified against `all_tools()`). Extend this
    // slice when new tools ship that need a CHANGELOG-truth gate.
    let recent_tools: &[&str] = &["propose_edit_plan"];
    for tool in recent_tools {
        assert!(
            unreleased.contains(tool),
            "CHANGELOG.md [Unreleased] should document `{}` (shipped MCP tool). \
             Update CHANGELOG when shipping tools so the next release notes \
             accurately list new capabilities.",
            tool
        );
    }

    // Run #15 shipped 4 REST routes mirroring high-value MCP tools. The
    // CHANGELOG must announce REST parity progress so dashboard consumers
    // know which tools are HTTP-reachable.
    assert!(
        unreleased.to_lowercase().contains("rest") || unreleased.contains("/api/"),
        "CHANGELOG.md [Unreleased] should mention REST/dashboard routes — \
         shipped REST parity progress is invisible without it."
    );
}

#[test]
fn test_agent_guide_tool_count_matches_expected() {
    // AGENT-GUIDE.md is the highest-blast-radius doc — every MCP agent reads
    // the intro on first call. Tool-count drift here is the +1 drift pattern
    // that slipped past Runs #16-#18 (intro said "31-tool" while reality was
    // 32 after Run #16). Catch the stale value AND require the current one.
    let guide = read_repo_file("docs/AGENT-GUIDE.md");

    let stale_dash = format!("{}-tool", EXPECTED_TOOL_COUNT - 1);
    let stale_space = format!("{} tools", EXPECTED_TOOL_COUNT - 1);
    assert!(
        !guide.contains(&stale_dash) && !guide.contains(&stale_space),
        "AGENT-GUIDE.md contains stale tool count `{}` or `{}` — update to {} \
         when shipping new tools so agents don't land on a +1 drift on first call",
        stale_dash,
        stale_space,
        EXPECTED_TOOL_COUNT
    );

    // The guide opens with the default surface: one section per tool.
    let tools = default_tool_names();
    assert!(
        guide.contains(&format!("## The {} tools", in_words(tools.len()))),
        "AGENT-GUIDE.md should open with the default surface and its size"
    );
    for tool in &tools {
        assert!(
            guide.contains(&format!("### `{tool}`")),
            "AGENT-GUIDE.md should have a section for the default tool `{tool}`"
        );
    }
    assert!(
        guide.contains("--tools legacy"),
        "AGENT-GUIDE.md should say how to get the earlier tools"
    );

    let expected_dash = format!("{}-tool", EXPECTED_TOOL_COUNT);
    let expected_space = format!("{} tools", EXPECTED_TOOL_COUNT);
    assert!(
        guide.contains(&expected_dash) || guide.contains(&expected_space),
        "AGENT-GUIDE.md should reference current tool count ({}) — expected `{}` or `{}`",
        EXPECTED_TOOL_COUNT,
        expected_dash,
        expected_space
    );
}

#[test]
fn test_agent_guide_mentions_rest_routes() {
    // Run #15 shipped 4 REST routes; Run #18 shipped a 5th (`/api/propose_edit_plan`).
    // AGENT-GUIDE pre-Run-#19 had zero `/api/` mentions — agents using
    // Ariadne over the dashboard surface had no decision-tree guidance for
    // REST vs MCP. This test asserts the agent-facing docs include a REST
    // section once the surface is non-trivial.
    let guide = read_repo_file("docs/AGENT-GUIDE.md");
    assert!(
        guide.contains("/api/"),
        "AGENT-GUIDE.md should mention the `/api/` REST surface — there are 5+ \
         REST routes mirroring MCP tools but agent docs ignore them"
    );

    // At least 2 specific REST routes must appear so the doc names the
    // surface, not just gestures at it.
    let rest_routes: &[&str] = &[
        "/api/entry_points",
        "/api/complexity_hotspots",
        "/api/god_objects",
        "/api/dependency_path",
        "/api/propose_edit_plan",
    ];
    let hits: Vec<&str> = rest_routes
        .iter()
        .copied()
        .filter(|r| guide.contains(r))
        .collect();
    assert!(
        hits.len() >= 2,
        "AGENT-GUIDE.md should mention at least 2 specific REST routes by name; \
         found: {:?}",
        hits
    );
}

#[test]
fn test_changelog_rest_parity_lists_all_mirrors() {
    // CHANGELOG `[Unreleased]` "Dashboard REST parity" section pre-Run-#19
    // listed 4 routes from Run #15 but missed Run #18's
    // `/api/propose_edit_plan`. This test asserts every currently-shipped
    // REST mirror appears in the [Unreleased] section so the next release
    // notes don't go out as a shipped lie.
    let changelog = read_repo_file("CHANGELOG.md");
    let unreleased = current_release_notes(&changelog);

    for route in REST_MIRRORS {
        assert!(
            unreleased.contains(route),
            "CHANGELOG.md [Unreleased] should list `{}` — REST parity progress \
             is invisible without it. Update CHANGELOG when shipping new REST \
             routes so release notes accurately list new surfaces.",
            route
        );
    }
}

#[test]
fn test_readme_competitor_table_targets_current_field() {
    // The README comparison must name the tools that lead the field today,
    // and say when it was checked. Reviewed 2026-11-29 against each
    // project's README; a table that compares against yesterday's field is
    // a stale claim on the front door.
    let readme = read_repo_file("README.md");
    let current_field = ["codebase-memory-mcp", "CodeGraph", "GitNexus", "Serena"];
    let hits: Vec<&str> = current_field
        .iter()
        .copied()
        .filter(|t| readme.contains(t))
        .collect();
    assert!(
        hits.len() >= 3,
        "README comparison should name at least 3 of the current field \
         ({:?}); found: {:?}",
        current_field,
        hits
    );
    assert!(
        readme.contains("as of 20"),
        "README comparison must state the date it was verified (`as of YYYY-MM-DD`)"
    );
}

// ---------------------------------------------------------------------------
// Honest front door — one owner in every URL, no projections, and no measured
// figure without the command that reproduces it.
// ---------------------------------------------------------------------------

/// The GitHub owner every install and project URL must use.
const CANONICAL_OWNER: &str = "rembrandtreyes";

/// Owners named in `github.com/<owner>/ariadne`-style URLs in `text`.
fn ariadne_url_owners(text: &str) -> Vec<String> {
    let mut owners = Vec::new();
    for host in ["github.com/", "githubusercontent.com/"] {
        let mut rest = text;
        while let Some(pos) = rest.find(host) {
            rest = &rest[pos + host.len()..];
            let owner: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .collect();
            let after = &rest[owner.len()..];
            if !owner.is_empty() && after.starts_with("/ariadne") {
                owners.push(owner);
            }
        }
    }
    owners
}

#[test]
fn test_project_urls_use_the_canonical_owner() {
    for file in [
        "README.md",
        "install.sh",
        "Cargo.toml",
        "homebrew/ariadne.rb",
        ".github/SECURITY.md",
    ] {
        let content = read_repo_file(file);
        for owner in ariadne_url_owners(&content) {
            assert_eq!(
                owner, CANONICAL_OWNER,
                "{file} points at github.com/{owner}/ariadne — every project \
                 URL must use the canonical owner `{CANONICAL_OWNER}`"
            );
        }
    }
    assert!(
        !ariadne_url_owners(&read_repo_file("README.md")).is_empty(),
        "README should link to the repository"
    );
}

#[test]
fn test_readme_has_no_scale_projections() {
    let readme = read_repo_file("README.md");
    assert!(
        !readme.contains("Scale Projections") && !readme.contains("extrapolat"),
        "README must not publish extrapolated scale figures — only measured ones"
    );
}

/// Units that mark a number as a measured performance or cost figure.
const FIGURE_UNITS: &[&str] = &[
    "ms", "sec", "seconds", "min", "tokens", "token", "%", "×", "KB", "MB",
];

/// Lines outside fenced code blocks that state a measured figure: a number
/// with a time, size, ratio or token unit, or a number written as a bound or
/// estimate (`<5`, `~20`). Returned with the heading of their section.
fn measured_figure_lines(markdown: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut heading = String::from("(top)");
    let mut in_fence = false;
    for line in markdown.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if trimmed.starts_with('#') {
            heading = trimmed.trim_start_matches('#').trim().to_string();
            continue;
        }
        if line_states_a_figure(line) {
            found.push((heading.clone(), line.to_string()));
        }
    }
    found
}

fn line_states_a_figure(line: &str) -> bool {
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.' || chars[i] == ',') {
            i += 1;
        }
        // A digit run inside a word (`v2`, `sha256`, `FTS5`) is not a figure.
        if start > 0 && chars[start - 1].is_alphanumeric() {
            continue;
        }
        let bound_or_estimate =
            start > 0 && matches!(chars[start - 1], '<' | '>' | '~' | '≤' | '≥');
        let mut rest: String = chars[i..].iter().collect();
        if let Some(stripped) = rest.strip_prefix(['K', 'k', 'M']) {
            rest = stripped.to_string();
        }
        let rest = rest.strip_prefix(' ').unwrap_or(&rest);
        let unit = FIGURE_UNITS.iter().any(|unit| {
            rest.strip_prefix(unit)
                .is_some_and(|after| !after.starts_with(|c: char| c.is_alphanumeric()))
        });
        // `0.73s`, `45s` — a bare `s` glued to the number.
        let seconds =
            chars.get(i) == Some(&'s') && !chars.get(i + 1).is_some_and(|c| c.is_alphanumeric());
        if unit || seconds || bound_or_estimate {
            return true;
        }
    }
    false
}

fn assert_figures_cite_a_bench_command(file: &str) {
    let content = read_repo_file(file);
    let sections = split_sections(&content);
    for (heading, line) in measured_figure_lines(&content) {
        let body = sections
            .iter()
            .find(|(h, _)| *h == heading)
            .map(|(_, body)| body.as_str())
            .unwrap_or("");
        assert!(
            body.contains("bench/"),
            "{file}, section `{heading}`, states a measured figure without \
             naming the `bench/…` command that reproduces it:\n  {line}"
        );
    }
}

/// Split markdown into (heading, body) pairs; fenced code is part of the body.
fn split_sections(markdown: &str) -> Vec<(String, String)> {
    let mut sections = vec![(String::from("(top)"), String::new())];
    let mut in_fence = false;
    for line in markdown.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
        }
        if !in_fence && trimmed.starts_with('#') {
            let heading = trimmed.trim_start_matches('#').trim().to_string();
            sections.push((heading, String::new()));
            continue;
        }
        if let Some((_, body)) = sections.last_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    sections
}

#[test]
fn test_figure_scanner_recognises_figures() {
    for figure in [
        "Cold index | 0.73s | tree-sitter",
        "queries are <2ms instead of ~20ms",
        "costs ~3K tokens via Read",
        "about 12,000 tokens",
        "~20× fewer",
        "Sub-5ms resident query latency",
        "resolves 98% of edges",
        "definitions take 9.8 KB",
    ] {
        assert!(line_states_a_figure(figure), "should flag: {figure}");
    }
    for plain in [
        "Ariadne ships 32 MCP tools grouped by intent.",
        "Per-file 0–1 risk score",
        "never a 5xx",
        "Top 50 symbols by combined fan-in × fan-out",
        "| Languages | 9 | 164 languages and file formats |",
        "FTS5 full-text index, sha256 checksums, v2 schema",
        "as of 2026-11-29",
    ] {
        assert!(!line_states_a_figure(plain), "should not flag: {plain}");
    }
}

#[test]
fn test_readme_figures_cite_a_bench_command() {
    assert_figures_cite_a_bench_command("README.md");
}

#[test]
fn test_agent_guide_figures_cite_a_bench_command() {
    assert_figures_cite_a_bench_command("docs/AGENT-GUIDE.md");
}

#[test]
fn test_baseline_script_is_committed_and_executable() {
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("bench/baseline.sh");
    let meta = fs::metadata(&script).expect("bench/baseline.sh should exist");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert!(
            meta.permissions().mode() & 0o111 != 0,
            "bench/baseline.sh must be executable"
        );
    }
    assert!(meta.len() > 0);
    assert!(
        read_repo_file("README.md").contains("bench/baseline.sh"),
        "README should name the baseline command"
    );
}

#[test]
fn test_readme_documents_rest_mirrors() {
    // CHANGELOG and AGENT-GUIDE document the REST mirrors (guarded above and
    // by test_agent_guide_mentions_rest_routes) but README — the front door —
    // documented zero REST routes. Every shipped mirror must appear in README
    // so the dashboard's HTTP surface is discoverable where users first look.
    let readme = read_repo_file("README.md");
    for route in REST_MIRRORS {
        assert!(
            readme.contains(route),
            "README.md should document the `{}` REST mirror — the dashboard's \
             HTTP surface is invisible at the front door without it",
            route
        );
    }

    // Parity-count invariant: the Web Dashboard section's REST table must have
    // exactly one row per shipped mirror — a 6th route added to the const
    // without a README table row (or vice versa) fails here.
    let start = readme
        .find("### Web Dashboard")
        .expect("README should contain '### Web Dashboard' heading");
    let section = &readme[start..];
    let end = section[4..]
        .find("\n### ")
        .or_else(|| section[4..].find("\n## "))
        .map(|i| i + 4)
        .unwrap_or(section.len());
    let dash_section = &section[..end];
    let table_rows = dash_section
        .lines()
        .filter(|line| line.starts_with("| `") && line.contains("/api/"))
        .count();
    assert_eq!(
        table_rows,
        REST_MIRRORS.len(),
        "README Web Dashboard REST table should have exactly {} rows (one per \
         shipped mirror in REST_MIRRORS)",
        REST_MIRRORS.len()
    );
}

#[test]
fn test_readme_file_summary_mentions_parse_error_count() {
    // get_file_summary's response includes parse_error_count (the per-file
    // parse-trust signal). The README table row is read as the tool's
    // contract — it must mention the field.
    let readme = read_repo_file("README.md");
    assert!(
        readme.contains("parse_error_count"),
        "README.md should mention `parse_error_count` — get_file_summary's \
         response exposes it as the per-file parse-trust signal"
    );
}

// ---------------------------------------------------------------------------
// Pipeline phase count — executed truth vs every doc that states the number
// ---------------------------------------------------------------------------

#[test]
fn test_pipeline_phase_count_matches_docs() {
    // Executed truth: the pipeline reports one PhaseTiming per timed phase.
    let dir = tempfile::tempdir().expect("temp dir");
    fs::write(dir.path().join("a.py"), "def alpha():\n    pass\n").unwrap();
    let db = ariadne::db::Database::open_in_memory().expect("in-memory db");
    let stats = ariadne::pipeline::run_full_pipeline(
        &db,
        dir.path(),
        &ariadne::config::RepoConfig::default(),
    )
    .expect("pipeline");
    assert_eq!(
        stats.phase_durations.len(),
        EXPECTED_PHASE_COUNT,
        "the pipeline ran {} timed phases but EXPECTED_PHASE_COUNT says {} — \
         update the constant AND every doc that states the number",
        stats.phase_durations.len(),
        EXPECTED_PHASE_COUNT
    );

    // Docs that state the number must agree with the executed count.
    let phase_label = format!("{EXPECTED_PHASE_COUNT}-phase");
    let stale_label = format!("{}-phase", EXPECTED_PHASE_COUNT - 1);
    for file in [
        "src/lib.rs",
        "src/pipeline/mod.rs",
        "docs/CONTEXT.md",
        "CLAUDE.md",
    ] {
        let content = read_repo_file(file);
        assert!(
            content.contains(&phase_label),
            "{file} must describe the pipeline as {phase_label}"
        );
        assert!(
            !content.contains(&stale_label),
            "{file} still says {stale_label} — phase-count drift"
        );
    }
}

// ---------------------------------------------------------------------------
// MCP runtime instructions — the get_info string ships to every agent session
// ---------------------------------------------------------------------------

#[test]
fn test_mcp_server_instructions_match_tool_count() {
    let db = ariadne::db::Database::open_in_memory().expect("in-memory db");
    let service = ariadne::mcp::tools::AriadneService::new(db);
    let instructions = service
        .legacy_info()
        .instructions
        .expect("server should ship instructions");

    assert!(
        instructions.contains(&format!("{EXPECTED_TOOL_COUNT} tools total")),
        "get_info instructions must state the true tool count — agents plan \
         tool use from this string"
    );
    let stale = format!("{}-tool", EXPECTED_TOOL_COUNT - 1);
    assert!(
        !instructions.contains(&stale),
        "get_info instructions still reference `{stale}` — this string ships \
         to every agent session and was previously missed by doc scans that \
         only cover markdown files"
    );
}

#[test]
fn test_default_server_instructions_name_every_default_tool() {
    let db = ariadne::db::Database::open_in_memory().expect("in-memory db");
    let service = ariadne::mcp::tools::AriadneService::new(db);
    let server = ariadne::mcp::AriadneServer::new(service, ariadne::mcp::ToolProfile::Default);
    let instructions = server
        .info()
        .instructions
        .expect("server should ship instructions");
    for tool in default_tool_names() {
        assert!(
            instructions.contains(&format!("`{tool}`")),
            "the default server's instructions must say when to use `{tool}`"
        );
    }
    assert!(
        !instructions.contains(&format!("{EXPECTED_TOOL_COUNT} tools")),
        "the default server's instructions still describe the legacy surface"
    );
}

// ---------------------------------------------------------------------------
// Project CLAUDE.md — the agent-facing structure map must not lie either
// ---------------------------------------------------------------------------

#[test]
fn test_claude_md_matches_tool_count() {
    let claude_md = read_repo_file("CLAUDE.md");
    let expected = format!(
        "{} default tools, {} legacy tools",
        default_tool_names().len(),
        EXPECTED_TOOL_COUNT
    );
    assert!(
        claude_md.contains(&expected),
        "CLAUDE.md's structure map must state the true MCP tool counts \
         (`{expected}`) — it previously said 10 while the server shipped 32"
    );
}

// ---------------------------------------------------------------------------
// README CLI truthfulness — every documented invocation must exist in the
// binary. Phantom flags (dead-code --threshold, watch --dash) shipped before;
// this pins every ```bash block to `--help` reality.
// ---------------------------------------------------------------------------

fn readme_bash_invocations() -> Vec<(String, Vec<String>)> {
    let readme = read_repo_file("README.md");
    let mut invocations = Vec::new();
    let mut in_bash = false;
    for line in readme.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_bash = trimmed == "```bash";
            continue;
        }
        if !in_bash || trimmed.starts_with('#') {
            continue;
        }
        let Some(rest) = trimmed.strip_prefix("ariadne ") else {
            continue;
        };
        let tokens: Vec<&str> = rest.split_whitespace().collect();
        let Some(sub) = tokens.first() else { continue };
        if sub.starts_with('-') {
            continue;
        }
        let flags: Vec<String> = tokens
            .iter()
            .filter(|t| t.starts_with("--"))
            .map(|t| t.split('=').next().unwrap_or(t).to_string())
            .collect();
        invocations.push((sub.to_string(), flags));
    }
    invocations
}

#[test]
fn test_readme_cli_commands_and_flags_exist() {
    use std::collections::HashMap;
    use std::process::Command;

    let bin = env!("CARGO_BIN_EXE_ariadne");
    let invocations = readme_bash_invocations();
    assert!(
        !invocations.is_empty(),
        "README should document at least one `ariadne` invocation in a bash block"
    );

    let mut help_cache: HashMap<String, String> = HashMap::new();
    for (sub, flags) in invocations {
        let help = help_cache.entry(sub.clone()).or_insert_with(|| {
            let out = Command::new(bin)
                .args([sub.as_str(), "--help"])
                .output()
                .expect("failed to run ariadne --help");
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            )
        });
        // The usage line names the executable: `ariadne.exe` on Windows.
        let usage = [
            format!("Usage: ariadne {sub}"),
            format!("Usage: ariadne.exe {sub}"),
        ];
        assert!(
            usage.iter().any(|line| help.contains(line.as_str())),
            "README documents `ariadne {sub}` but the binary does not accept \
             that subcommand — help said:\n{help}"
        );
        for flag in flags {
            assert!(
                help.contains(&flag),
                "README documents `ariadne {sub} {flag}` but `{flag}` is not \
                 in `ariadne {sub} --help` — phantom flags erode every other \
                 claim in the README"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// One owner in every URL that leads to this repository
// ---------------------------------------------------------------------------

#[test]
fn test_every_repository_url_names_the_same_owner() {
    // The owner in Cargo.toml is the reference: a README, an installer or a
    // package manifest that points somewhere else sends a user to a
    // repository that is not this one.
    let manifest = read_repo_file("Cargo.toml");
    let owner = manifest
        .lines()
        .find_map(|line| line.strip_prefix("repository = \"https://github.com/"))
        .and_then(|rest| rest.split('/').next())
        .expect("Cargo.toml names the repository");

    for file in [
        "README.md",
        "CONTRIBUTING.md",
        "install.sh",
        "install.ps1",
        "homebrew/ariadne.rb",
        "npm/package.json",
        "npm/install.js",
        "npm/README.md",
        "plugin/.claude-plugin/plugin.json",
        "plugin/skills/ariadne/SKILL.md",
    ] {
        let content = read_repo_file(file);
        for marker in ["github.com/", "githubusercontent.com/"] {
            for (at, _) in content.match_indices(marker) {
                let rest = &content[at + marker.len()..];
                let mut parts = rest.split(|c: char| !(c.is_alphanumeric() || "-_.".contains(c)));
                let (Some(found), Some(repo)) = (parts.next(), parts.next()) else {
                    continue;
                };
                if repo.trim_end_matches(".git") == "ariadne" {
                    assert_eq!(found, owner, "{file} points at github.com/{found}/ariadne");
                }
            }
        }
    }
    // The installers build the URL from a variable; it must hold the owner.
    for file in ["install.sh", "install.ps1", "npm/install.js"] {
        assert!(
            read_repo_file(file).contains(&format!("{owner}/ariadne")),
            "{file} should name {owner}/ariadne"
        );
    }
}

/// The rules `ariadne check` can report, as the README tables them, are the
/// rules the code has: none missing, none invented.
#[test]
fn test_readme_check_rules_match_the_code() {
    let readme = read_repo_file("README.md");
    let section = readme
        .split("## Change safety")
        .nth(1)
        .and_then(|rest| rest.split("\n## ").next())
        .expect("README has a `## Change safety` section");
    let mut documented: Vec<String> = section
        .lines()
        .filter(|line| line.starts_with("| `"))
        .filter_map(|line| line.split('`').nth(1))
        .filter(|cell| !cell.starts_with("edit-"))
        .map(str::to_string)
        .collect();
    documented.sort();
    let mut in_code: Vec<String> = ariadne::analysis::check::RULES
        .iter()
        .map(|(id, _)| id.to_string())
        .collect();
    in_code.sort();
    assert_eq!(
        documented, in_code,
        "README's rule table and `check::RULES` differ"
    );
}

/// The README's headline on the compiler check names as many repositories
/// and languages as `bench/oracle/repos.json` measures. It fell behind once,
/// naming 18 repositories in 7 languages after the check covered 33 in 13.
#[test]
fn the_headline_compiler_check_names_every_repository_measured() {
    let repos: serde_json::Value =
        serde_json::from_str(&read_repo_file("bench/oracle/repos.json")).expect("repos.json");
    let repos = repos["repos"].as_array().expect("repos array");
    let languages: std::collections::HashSet<&str> = repos
        .iter()
        .map(|r| r["language"].as_str().expect("language"))
        .collect();
    let readme = read_repo_file("README.md");
    let row = readme
        .lines()
        .find(|l| l.starts_with("| Do the call edges agree with a compiler? |"))
        .expect("the README's headline row on the compiler check");
    assert!(
        row.contains(&format!("over {} repositories", repos.len())),
        "the headline should say `over {} repositories`: {row}",
        repos.len()
    );
    assert!(
        row.contains(&format!("in all {} languages", languages.len())),
        "the headline should say `in all {} languages`: {row}",
        languages.len()
    );
}
