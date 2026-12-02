//! Packages of an npm, Yarn or pnpm workspace import each other by name
//! (`@acme/common`), and their manifests name build output that is not
//! committed. A call across packages links to the source the output is
//! built from.

mod common;

use std::fs;

use ariadne::config::RepoConfig;
use ariadne::db::Database;
use ariadne::pipeline::run_full_pipeline;
use common::{assert_target, assert_unlinked, calls_of};

/// A monorepo laid out as Nx lays one out over npm workspaces.
fn monorepo() -> Vec<(&'static str, &'static str)> {
    vec![
        (
            "package.json",
            r#"{ "name": "acme", "private": true, "workspaces": ["apps/*", "libs/*"] }"#,
        ),
        // `main` names CommonJS output that only a build writes.
        (
            "libs/common/package.json",
            r#"{ "name": "@acme/common", "main": "lib/cjs/index.js" }"#,
        ),
        (
            "libs/common/src/index.ts",
            "export * from './dates'\nexport * from './enums'\n",
        ),
        (
            "libs/common/src/dates.ts",
            "export function toISODate(d: Date): string {\n  return d.toISOString()\n}\n",
        ),
        (
            "libs/common/src/enums.ts",
            "export function statusLabel(s: string): string {\n  return s\n}\n",
        ),
        // `exports` names the source for `.`, and output for a subpath.
        (
            "libs/cloud/package.json",
            r#"{
                "name": "@acme/cloud",
                "main": "./dist/index.js",
                "types": "./dist/index.d.ts",
                "exports": {
                    ".": { "require": "./dist/index.js", "types": "./dist/index.d.ts", "default": "./src/index.ts" },
                    "./testing": { "require": "./dist/lib/store/test-store.js" }
                }
            }"#,
        ),
        (
            "libs/cloud/src/index.ts",
            "export function upload(name: string): void {}\n",
        ),
        (
            "libs/cloud/src/lib/store/test-store.ts",
            "export function fakeStore(): void {}\n",
        ),
        ("apps/api/package.json", r#"{ "name": "api" }"#),
        (
            "apps/api/src/handler.ts",
            "import { toISODate } from '@acme/common'\n\
             import { statusLabel } from '@acme/common/lib/esm/enums'\n\
             import { upload } from '@acme/cloud'\n\
             import { fakeStore } from '@acme/cloud/testing'\n\
             import { render } from 'react'\n\
             export function handle(): void {\n\
             \x20 toISODate(new Date())\n\
             \x20 statusLabel('open')\n\
             \x20 upload('x')\n\
             \x20 fakeStore()\n\
             \x20 render()\n\
             }\n",
        ),
    ]
}

fn write(root: &std::path::Path, files: &[(&str, &str)]) {
    for (path, content) in files {
        let full = root.join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, content).unwrap();
    }
}

#[test]
fn calls_across_workspace_packages_link_to_their_sources() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), &monorepo());
    let calls = calls_of(dir.path());
    let handler = "apps/api/src/handler.ts";
    // Through an unbuilt `main` and the package's barrel.
    assert_target(
        &calls,
        handler,
        7,
        "toISODate",
        "libs/common/src/dates.ts:toISODate",
    );
    // A subpath into the output directory names the same source tree.
    assert_target(
        &calls,
        handler,
        8,
        "statusLabel",
        "libs/common/src/enums.ts:statusLabel",
    );
    // `exports` that names the source.
    assert_target(
        &calls,
        handler,
        9,
        "upload",
        "libs/cloud/src/index.ts:upload",
    );
    // A subpath export that names output.
    assert_target(
        &calls,
        handler,
        10,
        "fakeStore",
        "libs/cloud/src/lib/store/test-store.ts:fakeStore",
    );
    // An installed package is still outside the repository.
    assert_unlinked(&calls, handler, 11, "render", "external");
}

#[test]
fn workspace_imports_are_internal_and_resolved() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), &monorepo());
    let db = Database::open_in_memory().unwrap();
    run_full_pipeline(&db, dir.path(), &RepoConfig::default()).unwrap();
    let rows: Vec<(String, Option<String>, bool)> = db
        .conn()
        .prepare(
            "SELECT i.module_path, t.path, i.is_external
             FROM imports i LEFT JOIN files t ON t.id = i.resolved_file_id
             JOIN files f ON f.id = i.file_id
             WHERE f.path = 'apps/api/src/handler.ts' ORDER BY i.line",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let resolved = |module: &str| {
        rows.iter()
            .find(|(m, _, _)| m == module)
            .unwrap_or_else(|| panic!("no import of {module}: {rows:?}"))
            .clone()
    };
    assert_eq!(
        resolved("@acme/common"),
        (
            "@acme/common".into(),
            Some("libs/common/src/index.ts".into()),
            false
        )
    );
    assert_eq!(
        resolved("@acme/common/lib/esm/enums").1.as_deref(),
        Some("libs/common/src/enums.ts")
    );
    assert_eq!(
        resolved("@acme/cloud").1.as_deref(),
        Some("libs/cloud/src/index.ts")
    );
    assert_eq!(resolved("react"), ("react".into(), None, true));
}

#[test]
fn a_tsconfig_path_is_tried_before_the_workspace_package() {
    let mut files = monorepo();
    files.push((
        "apps/api/tsconfig.json",
        r#"{ "compilerOptions": { "paths": { "@acme/cloud/testing": ["../../libs/cloud/src/mock.ts"] } } }"#,
    ));
    files.push((
        "libs/cloud/src/mock.ts",
        "export function fakeStore(): void {}\n",
    ));
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), &files);
    let calls = calls_of(dir.path());
    assert_target(
        &calls,
        "apps/api/src/handler.ts",
        10,
        "fakeStore",
        "libs/cloud/src/mock.ts:fakeStore",
    );
}

#[test]
fn a_package_the_workspace_does_not_declare_is_not_imported_by_name() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        &[
            ("package.json", r#"{ "workspaces": ["packages/*"] }"#),
            (
                "packages/app/src/main.ts",
                "import { render } from 'react'\nexport function main(): void {\n  render()\n}\n",
            ),
            // A fixture that happens to carry an installed package's name.
            ("fixtures/react/package.json", r#"{ "name": "react" }"#),
            (
                "fixtures/react/index.ts",
                "export function render(): void {}\n",
            ),
        ],
    );
    let calls = calls_of(dir.path());
    assert_unlinked(&calls, "packages/app/src/main.ts", 3, "render", "external");
}

#[test]
fn pnpm_workspace_packages_resolve() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        &[
            ("pnpm-workspace.yaml", "packages:\n  - 'packages/*'\n"),
            (
                "packages/shared/package.json",
                r#"{ "name": "shared", "exports": { ".": "./dist/index.mjs" } }"#,
            ),
            (
                "packages/shared/src/index.mts",
                "export function helper(): number {\n  return 1\n}\n",
            ),
            (
                "packages/web/src/page.ts",
                "import { helper } from 'shared'\nexport function page(): number {\n  return helper()\n}\n",
            ),
        ],
    );
    let calls = calls_of(dir.path());
    assert_target(
        &calls,
        "packages/web/src/page.ts",
        3,
        "helper",
        "packages/shared/src/index.mts:helper",
    );
}
