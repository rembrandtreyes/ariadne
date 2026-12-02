//! The packages of the repository's own workspace, by the name other
//! packages import them by.
//!
//! In an npm, Yarn, pnpm or Lerna workspace, and in the Nx and Turborepo
//! monorepos built on one, a package imports another by its `package.json`
//! name: `import { f } from "@acme/common"`. The package manager links that
//! name into `node_modules`, and the runtime and the compiler follow the
//! package's `exports`, `types` or `main` from there. Those often name build
//! output (`dist/index.js`, `lib/cjs/index.js`) that is not committed. Such a
//! specifier is resolved here to the source the output is built from, as an
//! editor reaches it through declaration maps once the package is built.
//!
//! The packages are those a workspace declares: the `workspaces` of a
//! `package.json` (an array, or Yarn's `{ "packages": [...] }`), and the
//! `packages` of a `pnpm-workspace.yaml` or a `lerna.json`. A `package.json`
//! elsewhere, such as a test fixture's, is linked by no package manager, and
//! an import of its name reaches an installed package. Two declared packages
//! of one name make the name ambiguous, and it resolves to neither.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};

/// Directory names that hold build output rather than sources.
const OUTPUT_DIRS: &[&str] = &[
    "dist", "lib", "build", "out", "cjs", "esm", "es", "es5", "es2015", "esm5", "esm2015", "mjs",
    "commonjs", "module", "types", "typings", "umd", "_cjs", "_esm", "_types",
];

/// How many output directories one path can be nested in (`lib/cjs/`).
const MAX_OUTPUT_DEPTH: usize = 2;

/// Where the sources an output file is built from are looked for, under the
/// package's directory.
const SOURCE_DIRS: &[&str] = &["src", ""];

/// `exports` conditions, those most likely to name sources first. Any other
/// condition is tried after these.
const CONDITIONS: &[&str] = &[
    "source",
    "development",
    "import",
    "module",
    "require",
    "node",
    "browser",
    "default",
    "types",
    "typings",
];

/// Fields of a manifest that name the package's entry point, in the order
/// they are tried when its `exports` name no file.
const ENTRY_FIELDS: &[&str] = &["source", "module", "main", "types", "typings"];

/// Extensions of declaration files, which describe a module and hold no code.
const DECLARATIONS: &[&str] = &[".d.ts", ".d.mts", ".d.cts"];

#[derive(Debug, Clone)]
struct Package {
    /// Its directory, from the repository root; `""` for the root.
    dir: String,
    /// Its `exports`, as written.
    exports: Option<serde_json::Value>,
    /// What its entry fields name, in the order of [`ENTRY_FIELDS`].
    entries: Vec<String>,
}

/// The workspace packages of one repository, by name.
#[derive(Debug, Default)]
pub struct WorkspacePackages {
    by_name: HashMap<String, Package>,
}

impl WorkspacePackages {
    /// The workspace packages among the directories that hold `files`
    /// (paths from `root`, with forward slashes) or are above them.
    pub fn discover<'a>(root: &Path, files: impl IntoIterator<Item = &'a str>) -> Self {
        let mut dirs: HashSet<&str> = HashSet::new();
        for file in files {
            let mut dir = parent(file);
            while let Some(d) = dir {
                if !dirs.insert(d) {
                    break;
                }
                dir = parent(d);
            }
        }
        let mut sorted: Vec<&str> = dirs.into_iter().collect();
        sorted.sort_unstable();

        let mut found: HashMap<String, Package> = HashMap::new();
        let mut ambiguous: HashSet<String> = HashSet::new();
        for workspace in &sorted {
            let patterns = declared_patterns(&root.join(workspace));
            let Some(members) = member_globs(&patterns) else {
                continue;
            };
            for dir in &sorted {
                let Some(relative) = below(workspace, dir) else {
                    continue;
                };
                if !members.is_match(relative) {
                    continue;
                }
                let Some((name, package)) = read_package(root, dir) else {
                    continue;
                };
                match found.get(&name) {
                    Some(earlier) if earlier.dir != package.dir => {
                        ambiguous.insert(name);
                    }
                    Some(_) => {}
                    None => {
                        found.insert(name, package);
                    }
                }
            }
        }
        for name in ambiguous {
            found.remove(&name);
        }
        Self { by_name: found }
    }

    /// Whether no workspace package was found.
    pub fn is_empty(&self) -> bool {
        self.by_name.is_empty()
    }

    /// The paths from the repository root a bare specifier can name in a
    /// workspace package, most likely first, each to be tried as a module
    /// path: as written, with an extension added, and as a directory.
    /// `None` when the specifier names no workspace package.
    pub fn candidates(&self, specifier: &str) -> Option<Vec<String>> {
        let (package, subpath) = self.split(specifier)?;
        let mut written: Vec<String> = Vec::new();
        if let Some(exports) = &package.exports {
            written.extend(export_targets(exports, subpath));
        }
        if subpath.is_empty() {
            written.extend(package.entries.iter().cloned());
        } else {
            written.push(subpath.to_string());
        }
        let written: Vec<String> = written.iter().map(|t| clean(t)).collect();

        let mut out: Vec<String> = Vec::new();
        let mut push = |path: String| {
            let path = join(&package.dir, &path);
            if !out.contains(&path) {
                out.push(path);
            }
        };
        // A committed file as written: a source entry, or a JavaScript
        // package's own code.
        for target in written.iter().filter(|t| !is_declaration(t)) {
            push(target.clone());
        }
        // The sources output is built from.
        for target in &written {
            for source in sources_of_output(target) {
                push(source);
            }
        }
        if subpath.is_empty() {
            push("src/index".to_string());
            push("index".to_string());
        }
        // A committed declaration file, the last thing that describes it.
        for target in written.iter().filter(|t| is_declaration(t)) {
            push(target.clone());
        }
        Some(out)
    }

    /// The package a bare specifier names, and the path after its name:
    /// `@acme/common/lib/x` is `@acme/common` and `lib/x`.
    fn split<'s>(&self, specifier: &'s str) -> Option<(&Package, &'s str)> {
        if specifier.starts_with('.') || specifier.starts_with('/') {
            return None;
        }
        let mut parts = specifier.splitn(3, '/');
        let first = parts.next()?;
        let (name_len, rest) = if first.starts_with('@') {
            let second = parts.next()?;
            (first.len() + 1 + second.len(), parts.next())
        } else {
            (first.len(), specifier.split_once('/').map(|(_, r)| r))
        };
        let package = self.by_name.get(&specifier[..name_len])?;
        Some((package, rest.unwrap_or("")))
    }
}

/// The directory a path is in; `None` above the root.
fn parent(path: &str) -> Option<&str> {
    if path.is_empty() {
        return None;
    }
    Some(path.rfind('/').map_or("", |at| &path[..at]))
}

/// `dir` from `workspace`, when it is at or below it.
fn below<'d>(workspace: &str, dir: &'d str) -> Option<&'d str> {
    if workspace.is_empty() {
        return Some(dir);
    }
    if dir == workspace {
        return Some("");
    }
    dir.strip_prefix(workspace)?.strip_prefix('/')
}

/// `path` under a package's directory.
fn join(dir: &str, path: &str) -> String {
    match (dir.is_empty(), path.is_empty()) {
        (true, _) => path.to_string(),
        (false, true) => dir.to_string(),
        (false, false) => format!("{dir}/{path}"),
    }
}

/// A manifest's path without its leading `./` or trailing `/`.
fn clean(path: &str) -> String {
    let mut path = path.trim();
    while let Some(rest) = path.strip_prefix("./") {
        path = rest;
    }
    path.trim_end_matches('/').to_string()
}

fn is_declaration(path: &str) -> bool {
    DECLARATIONS.iter().any(|ext| path.ends_with(ext))
}

/// The member patterns a directory's workspace files declare.
fn declared_patterns(dir: &Path) -> Vec<String> {
    let mut patterns = Vec::new();
    if let Some(manifest) = read_json(&dir.join("package.json")) {
        let list = match manifest.get("workspaces") {
            Some(serde_json::Value::Object(yarn)) => yarn.get("packages"),
            other => other,
        };
        patterns.extend(strings(list));
    }
    if let Some(lerna) = read_json(&dir.join("lerna.json")) {
        patterns.extend(strings(lerna.get("packages")));
    }
    for name in ["pnpm-workspace.yaml", "pnpm-workspace.yml"] {
        let Ok(text) = std::fs::read_to_string(dir.join(name)) else {
            continue;
        };
        if let Ok(yaml) = serde_yaml::from_str::<serde_yaml::Value>(&text) {
            if let Some(list) = yaml.get("packages").and_then(|p| p.as_sequence()) {
                patterns.extend(list.iter().filter_map(|p| p.as_str().map(str::to_string)));
            }
        }
    }
    patterns
}

fn strings(value: Option<&serde_json::Value>) -> Vec<String> {
    value
        .and_then(|v| v.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|p| p.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// The directories, from the workspace's own, its patterns take in: every
/// pattern not starting with `!`, less those that do. `None` when it
/// declares none.
fn member_globs(patterns: &[String]) -> Option<Members> {
    let mut include = GlobSetBuilder::new();
    let mut exclude = GlobSetBuilder::new();
    let mut any = false;
    for pattern in patterns {
        let (negated, pattern) = match pattern.strip_prefix('!') {
            Some(rest) => (true, rest),
            None => (false, pattern.as_str()),
        };
        let pattern = clean(pattern);
        if pattern.is_empty() {
            continue;
        }
        let Ok(glob) = GlobBuilder::new(&pattern).literal_separator(true).build() else {
            continue;
        };
        if negated {
            exclude.add(glob);
        } else {
            include.add(glob);
            any = true;
        }
    }
    if !any {
        return None;
    }
    Some(Members {
        include: include.build().ok()?,
        exclude: exclude.build().ok()?,
    })
}

struct Members {
    include: GlobSet,
    exclude: GlobSet,
}

impl Members {
    fn is_match(&self, dir: &str) -> bool {
        !dir.is_empty() && self.include.is_match(dir) && !self.exclude.is_match(dir)
    }
}

fn read_json(path: &Path) -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// A package's name and what its manifest says about its entry points.
fn read_package(root: &Path, dir: &str) -> Option<(String, Package)> {
    let manifest = read_json(&root.join(dir).join("package.json"))?;
    let name = manifest.get("name")?.as_str()?.to_string();
    let entries = ENTRY_FIELDS
        .iter()
        .filter_map(|field| manifest.get(*field)?.as_str().map(str::to_string))
        .collect();
    let package = Package {
        dir: dir.to_string(),
        exports: manifest.get("exports").cloned(),
        entries,
    };
    Some((name, package))
}

/// What a package's `exports` maps a subpath to, the targets of every
/// condition in the order of [`CONDITIONS`]. Empty when it maps none.
fn export_targets(exports: &serde_json::Value, subpath: &str) -> Vec<String> {
    let wanted = if subpath.is_empty() {
        ".".to_string()
    } else {
        format!("./{subpath}")
    };
    let map = match exports {
        serde_json::Value::Object(map) if map.keys().any(|k| k.starts_with('.')) => map,
        // A string, an array or an object of conditions is what `.` exports.
        other => {
            return if subpath.is_empty() {
                leaves(other)
            } else {
                Vec::new()
            }
        }
    };
    if let Some(value) = map.get(&wanted) {
        return leaves(value);
    }
    // A pattern (`./features/*`, `./*.js`) or, as older Node read them, a
    // folder (`./features/`). The longest prefix wins.
    let mut best: Option<(usize, Vec<String>)> = None;
    for (key, value) in map {
        let matched = if let Some(star) = key.find('*') {
            let (prefix, suffix) = (&key[..star], &key[star + 1..]);
            wanted
                .strip_prefix(prefix)
                .and_then(|rest| rest.strip_suffix(suffix))
                .map(|rest| {
                    let targets = leaves(value)
                        .into_iter()
                        .map(|t| t.replace('*', rest))
                        .collect();
                    (prefix.len(), targets)
                })
        } else if key.ends_with('/') {
            wanted.strip_prefix(key.as_str()).map(|rest| {
                let targets = leaves(value)
                    .into_iter()
                    .map(|t| format!("{t}{rest}"))
                    .collect();
                (key.len(), targets)
            })
        } else {
            None
        };
        if let Some((len, targets)) = matched {
            if best.as_ref().is_none_or(|(b, _)| len > *b) {
                best = Some((len, targets));
            }
        }
    }
    best.map(|(_, targets)| targets).unwrap_or_default()
}

/// Every path a target names, through nested conditions and fallbacks.
fn leaves(value: &serde_json::Value) -> Vec<String> {
    match value {
        serde_json::Value::String(path) => vec![path.clone()],
        serde_json::Value::Array(list) => list.iter().flat_map(leaves).collect(),
        serde_json::Value::Object(conditions) => {
            let mut keys: Vec<&String> = conditions.keys().collect();
            keys.sort_by_key(|k| {
                CONDITIONS
                    .iter()
                    .position(|c| c == k)
                    .unwrap_or(CONDITIONS.len())
            });
            keys.into_iter()
                .flat_map(|k| leaves(&conditions[k]))
                .collect()
        }
        _ => Vec::new(),
    }
}

/// The sources an output path, from the package's directory, can be built
/// from: `dist/x.js` from `src/x.ts`, `lib/cjs/x.js` from `src/x.ts`,
/// `dist/x.d.ts` from `src/x.ts`. Nearest output directory first.
fn sources_of_output(path: &str) -> Vec<String> {
    let path = DECLARATIONS
        .iter()
        .find_map(|ext| path.strip_suffix(ext))
        .unwrap_or(path);
    let segments: Vec<&str> = path.split('/').collect();
    let mut out = Vec::new();
    for depth in 1..=MAX_OUTPUT_DEPTH.min(segments.len().saturating_sub(1)) {
        if !segments[..depth].iter().all(|s| OUTPUT_DIRS.contains(s)) {
            break;
        }
        let rest = segments[depth..].join("/");
        for source in SOURCE_DIRS {
            out.push(join(source, &rest));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn write(root: &Path, files: &[(&str, &str)]) {
        for (path, content) in files {
            let full = root.join(path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(full, content).unwrap();
        }
    }

    fn discover(files: &[(&str, &str)]) -> WorkspacePackages {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), files);
        WorkspacePackages::discover(dir.path(), files.iter().map(|(p, _)| *p))
    }

    #[test]
    fn output_paths_map_to_their_sources() {
        assert_eq!(
            sources_of_output("dist/index.js"),
            ["src/index.js", "index.js"]
        );
        assert_eq!(
            sources_of_output("lib/cjs/index.js"),
            [
                "src/cjs/index.js",
                "cjs/index.js",
                "src/index.js",
                "index.js"
            ]
        );
        assert_eq!(sources_of_output("dist/index.d.ts"), ["src/index", "index"]);
        assert!(sources_of_output("index.js").is_empty());
        assert!(sources_of_output("src/index.ts").is_empty());
    }

    #[test]
    fn exports_conditions_patterns_and_folders() {
        let exports: serde_json::Value = serde_json::from_str(
            r#"{
                ".": { "types": "./dist/index.d.ts", "require": "./dist/index.js", "default": "./src/index.ts" },
                "./testing": { "require": "./dist/testing.js" },
                "./features/*": "./dist/features/*.js",
                "./features/special/*": "./dist/special/*.js",
                "./legacy/": "./dist/legacy/"
            }"#,
        )
        .unwrap();
        assert_eq!(
            export_targets(&exports, ""),
            ["./dist/index.js", "./src/index.ts", "./dist/index.d.ts"]
        );
        assert_eq!(export_targets(&exports, "testing"), ["./dist/testing.js"]);
        assert_eq!(
            export_targets(&exports, "features/a"),
            ["./dist/features/a.js"]
        );
        assert_eq!(
            export_targets(&exports, "features/special/b"),
            ["./dist/special/b.js"]
        );
        assert_eq!(
            export_targets(&exports, "legacy/x.js"),
            ["./dist/legacy/x.js"]
        );
        assert!(export_targets(&exports, "nothing").is_empty());

        let sugar: serde_json::Value = serde_json::from_str(r#""./index.js""#).unwrap();
        assert_eq!(export_targets(&sugar, ""), ["./index.js"]);
        assert!(export_targets(&sugar, "x").is_empty());
    }

    #[test]
    fn scoped_and_unscoped_names_split_from_their_subpaths() {
        let packages = discover(&[
            ("package.json", r#"{ "workspaces": ["packages/*"] }"#),
            ("packages/a/package.json", r#"{ "name": "@acme/a" }"#),
            ("packages/a/src/index.ts", ""),
            ("packages/b/package.json", r#"{ "name": "b" }"#),
            ("packages/b/index.js", ""),
        ]);
        assert_eq!(packages.split("@acme/a").unwrap().1, "");
        assert_eq!(packages.split("@acme/a/lib/x").unwrap().1, "lib/x");
        assert_eq!(packages.split("b/deep/y").unwrap().1, "deep/y");
        assert!(packages.split("@acme").is_none());
        assert!(packages.split("@acme/ab").is_none());
        assert!(packages.split("react").is_none());
        assert!(packages.split("./b").is_none());
    }

    #[test]
    fn unbuilt_main_resolves_to_the_source_entry() {
        let packages = discover(&[
            ("package.json", r#"{ "workspaces": ["libs/*"] }"#),
            (
                "libs/common/package.json",
                r#"{ "name": "@acme/common", "main": "lib/cjs/index.js" }"#,
            ),
            ("libs/common/src/index.ts", ""),
        ]);
        let found = packages.candidates("@acme/common").unwrap();
        assert_eq!(found[0], "libs/common/lib/cjs/index.js");
        assert!(found.contains(&"libs/common/src/index.js".to_string()));
        let sub = packages.candidates("@acme/common/lib/esm/enums").unwrap();
        assert!(
            sub.contains(&"libs/common/src/enums".to_string()),
            "{sub:?}"
        );
    }

    #[test]
    fn workspaces_of_every_kind_are_read() {
        let yarn = discover(&[
            (
                "package.json",
                r#"{ "workspaces": { "packages": ["pkgs/**"] } }"#,
            ),
            ("pkgs/deep/x/package.json", r#"{ "name": "x" }"#),
            ("pkgs/deep/x/index.ts", ""),
        ]);
        assert!(yarn.candidates("x").is_some());

        let pnpm = discover(&[
            (
                "pnpm-workspace.yaml",
                "packages:\n  - 'apps/*'\n  - '!apps/ignored'\n",
            ),
            ("apps/web/package.json", r#"{ "name": "web" }"#),
            ("apps/web/index.ts", ""),
            ("apps/ignored/package.json", r#"{ "name": "ignored" }"#),
            ("apps/ignored/index.ts", ""),
        ]);
        assert!(pnpm.candidates("web").is_some());
        assert!(pnpm.candidates("ignored").is_none());

        let lerna = discover(&[
            ("lerna.json", r#"{ "packages": ["modules/*"] }"#),
            ("modules/m/package.json", r#"{ "name": "m" }"#),
            ("modules/m/index.js", ""),
        ]);
        assert!(lerna.candidates("m").is_some());
    }

    #[test]
    fn undeclared_and_ambiguous_packages_resolve_to_nothing() {
        let packages = discover(&[
            ("package.json", r#"{ "workspaces": ["packages/*"] }"#),
            ("packages/a/package.json", r#"{ "name": "dup" }"#),
            ("packages/a/index.ts", ""),
            ("packages/b/package.json", r#"{ "name": "dup" }"#),
            ("packages/b/index.ts", ""),
            ("fixtures/react/package.json", r#"{ "name": "react" }"#),
            ("fixtures/react/index.js", ""),
        ]);
        assert!(packages.candidates("dup").is_none());
        assert!(packages.candidates("react").is_none());
    }

    #[test]
    fn no_workspace_means_no_packages() {
        let packages = discover(&[
            ("package.json", r#"{ "name": "app" }"#),
            ("lib/package.json", r#"{ "name": "lib" }"#),
            ("lib/index.ts", ""),
        ]);
        assert!(packages.is_empty());
    }
}
