//! Which files load a file, through imports: what `ariadne check` falls
//! back on to list the tests of a change that calls do not reach.
//!
//! A file depends on what it imports, and on what those import in turn.
//! Names are followed through re-exports: a test that takes `Button` from
//! `components/index.ts`, which re-exports a whole folder, depends on the
//! file that defines `Button` and not on its neighbours. A test that takes
//! the whole module (`import * as`, `import "./x"`, `require`, `import()`,
//! a mock) depends on everything it passes on. A type-only import is erased
//! before the code runs and is no dependency at all.
//!
//! A step from one package into another counts one more than a step within
//! one, a package being the nearest directory above a file that holds a
//! `package.json`. In a monorepo, a change to a shared library reaches the
//! tests of every app that loads it; the library's own tests stay nearest.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::db::Database;
use crate::parse::types::ImportKind;

/// What an import takes from the module it loads.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Take {
    /// One exported name; `default` for a default import.
    Name(String),
    /// Everything the module is and passes on.
    Whole,
}

/// The imports of a repository's index, by file.
#[derive(Debug, Default)]
pub struct ImportGraph {
    ids: HashMap<String, usize>,
    paths: Vec<String>,
    /// Imports each file makes for its own code.
    uses: Vec<Vec<(usize, Take)>>,
    /// Names each file passes on from another module, by the name it
    /// exports them under.
    reexports: Vec<HashMap<String, Vec<(usize, Take)>>>,
    /// Modules each file passes on whole (`export * from`).
    stars: Vec<Vec<usize>>,
    /// Names each file exports and defines itself.
    defines: Vec<HashSet<String>>,
    /// The package each file is in (see [`package_of`]).
    packages: Vec<Option<String>>,
}

impl ImportGraph {
    pub fn load(db: &Database) -> anyhow::Result<Self> {
        let conn = db.conn();
        let mut graph = ImportGraph::default();
        let mut stmt = conn.prepare(
            "SELECT f.path, COALESCE(t.path, i.resolved_path), i.imported_name,
                    COALESCE(i.original_name, i.imported_name), COALESCE(i.kind, 'named')
             FROM imports i
             JOIN files f ON f.id = i.file_id
             LEFT JOIN files t ON t.id = i.resolved_file_id
             WHERE t.path IS NOT NULL OR i.resolved_path IS NOT NULL
             ORDER BY f.path, i.line, i.id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?;
        for row in rows {
            let (from, to, name, original, kind) = row?;
            let from = graph.id(&from);
            let to = graph.id(&to);
            if from == to {
                continue;
            }
            match ImportKind::parse(&kind) {
                ImportKind::Type => {}
                ImportKind::Named => graph.uses[from].push((to, Take::Name(original))),
                ImportKind::Default => {
                    graph.uses[from].push((to, Take::Name("default".to_string())))
                }
                ImportKind::Reexport => graph.reexports[from]
                    .entry(name)
                    .or_default()
                    .push((to, Take::Name(original))),
                ImportKind::ReexportAll if name == "*" => graph.stars[from].push(to),
                // `export * as ns from`: one name for the whole module.
                ImportKind::ReexportAll => graph.reexports[from]
                    .entry(name)
                    .or_default()
                    .push((to, Take::Whole)),
                kind if kind.takes_whole_module() => graph.uses[from].push((to, Take::Whole)),
                _ => {}
            }
        }
        let mut stmt = conn.prepare(
            "SELECT DISTINCT f.path, s.name FROM symbols s JOIN files f ON f.id = s.file_id
             WHERE s.is_exported = 1",
        )?;
        let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get(1)?)))?;
        for row in rows {
            let (path, name) = row?;
            if let Some(&id) = graph.ids.get(&path) {
                graph.defines[id].insert(name);
            }
        }
        let root: Option<PathBuf> = conn
            .query_row("SELECT repo_path FROM services LIMIT 1", [], |row| {
                row.get::<_, String>(0)
            })
            .ok()
            .map(PathBuf::from)
            .filter(|root| root.is_dir());
        if let Some(root) = root {
            let mut known = HashMap::new();
            graph.packages = graph
                .paths
                .iter()
                .map(|path| package_of(&root, path, &mut known))
                .collect();
        } else {
            graph.packages = vec![None; graph.paths.len()];
        }
        Ok(graph)
    }

    /// What a step from `from` to `to` adds for crossing into another
    /// package: 1, or 0 within one.
    fn crossing(&self, from: usize, to: usize) -> u32 {
        u32::from(self.packages.get(from) != self.packages.get(to))
    }

    fn id(&mut self, path: &str) -> usize {
        if let Some(&id) = self.ids.get(path) {
            return id;
        }
        let id = self.paths.len();
        self.ids.insert(path.to_string(), id);
        self.paths.push(path.to_string());
        self.uses.push(Vec::new());
        self.reexports.push(HashMap::new());
        self.stars.push(Vec::new());
        self.defines.push(HashSet::new());
        id
    }

    /// Does `file` export `name`, itself or by passing it on?
    fn provides(
        &self,
        file: usize,
        name: &str,
        memo: &mut HashMap<(usize, String), bool>,
        visiting: &mut HashSet<usize>,
    ) -> bool {
        if let Some(&known) = memo.get(&(file, name.to_string())) {
            return known;
        }
        if self.reexports[file].contains_key(name) || self.defines[file].contains(name) {
            memo.insert((file, name.to_string()), true);
            return true;
        }
        // `export *` passes on every name but the default.
        if name == "default" || !visiting.insert(file) {
            return false;
        }
        let found = self.stars[file]
            .iter()
            .any(|&star| self.provides(star, name, memo, visiting));
        visiting.remove(&file);
        memo.insert((file, name.to_string()), found);
        found
    }

    /// Every file that loads one of `changed`, directly or through other
    /// files, with how far it is: 1 for a file that imports a changed one,
    /// and one more for each file whose own code is between them. A file
    /// that only passes names on (a barrel) adds nothing: taking `Button`
    /// from `components/index.ts` is as near as importing the file that
    /// defines it. Each step into another package adds one more. The
    /// changed files themselves are not listed.
    pub fn importers(&self, changed: &[&str]) -> HashMap<String, u32> {
        let files = self.paths.len();
        // Nodes: a file's own code (`file`), everything it is and passes on
        // (`files + file`), and one name it exports (from `2 * files`).
        let all = |file: usize| files + file;
        let mut names: HashMap<(usize, String), usize> = HashMap::new();
        let mut pending: Vec<(usize, String)> = Vec::new();
        // Edges reversed: from a node to the nodes that depend on it, with
        // the distance added: 1 for a file's own import, 0 within a file
        // and through a re-export, and 1 more into another package.
        let mut edges: Vec<Vec<(usize, u32)>> = vec![Vec::new(); 2 * files];
        let node = |take: &Take,
                    to: usize,
                    names: &mut HashMap<(usize, String), usize>,
                    pending: &mut Vec<(usize, String)>,
                    edges: &mut Vec<Vec<(usize, u32)>>| match take {
            Take::Whole => all(to),
            Take::Name(name) => *names.entry((to, name.clone())).or_insert_with(|| {
                pending.push((to, name.clone()));
                edges.push(Vec::new());
                edges.len() - 1
            }),
        };

        for file in 0..files {
            for (to, take) in &self.uses[file] {
                let target = node(take, *to, &mut names, &mut pending, &mut edges);
                edges[target].push((file, 1 + self.crossing(file, *to)));
            }
            edges[file].push((all(file), 0));
            for passed in self.reexports[file].values() {
                for (to, take) in passed {
                    let target = node(take, *to, &mut names, &mut pending, &mut edges);
                    edges[target].push((all(file), self.crossing(file, *to)));
                }
            }
            for &star in &self.stars[file] {
                edges[all(star)].push((all(file), self.crossing(file, star)));
            }
        }

        // Where each name a file is asked for comes from.
        let mut memo = HashMap::new();
        while let Some((file, name)) = pending.pop() {
            let here = names[&(file, name.clone())];
            if let Some(passed) = self.reexports[file].get(&name) {
                for (to, take) in passed.clone() {
                    let target = node(&take, to, &mut names, &mut pending, &mut edges);
                    edges[target].push((here, self.crossing(file, to)));
                }
                continue;
            }
            if self.defines[file].contains(&name) {
                edges[file].push((here, 0));
                continue;
            }
            let providers: Vec<usize> = self.stars[file]
                .iter()
                .copied()
                .filter(|&star| self.provides(star, &name, &mut memo, &mut HashSet::new()))
                .collect();
            if providers.is_empty() {
                // Not found where it is looked for: the file's own code.
                edges[file].push((here, 0));
            }
            for star in providers {
                let target = node(
                    &Take::Name(name.clone()),
                    star,
                    &mut names,
                    &mut pending,
                    &mut edges,
                );
                edges[target].push((here, self.crossing(file, star)));
            }
        }

        // The nearest each node is to a changed file's code.
        let mut distance: Vec<u32> = vec![u32::MAX; edges.len()];
        let mut queue: BinaryHeap<Reverse<(u32, usize)>> = BinaryHeap::new();
        for path in changed {
            if let Some(&file) = self.ids.get(*path) {
                distance[file] = 0;
                queue.push(Reverse((0, file)));
            }
        }
        while let Some(Reverse((at_distance, at))) = queue.pop() {
            if at_distance > distance[at] {
                continue;
            }
            for &(dependent, cost) in &edges[at] {
                let through = at_distance + cost;
                if through < distance[dependent] {
                    distance[dependent] = through;
                    queue.push(Reverse((through, dependent)));
                }
            }
        }
        let changed: HashSet<&str> = changed.iter().copied().collect();
        (0..files)
            .filter(|&file| {
                distance[file] != u32::MAX && !changed.contains(self.paths[file].as_str())
            })
            .map(|file| (self.paths[file].clone(), distance[file]))
            .collect()
    }
}

/// The package `path` is in: the nearest directory above it, the
/// repository's root included, that holds a `package.json`, from `root`;
/// `None` when none does. `known` remembers what each directory looked up
/// so far is in.
fn package_of(
    root: &Path,
    path: &str,
    known: &mut HashMap<String, Option<String>>,
) -> Option<String> {
    let mut looked: Vec<&str> = Vec::new();
    let mut dir = parent(path);
    let found = loop {
        let Some(at) = dir else {
            break None;
        };
        if let Some(found) = known.get(at) {
            break found.clone();
        }
        looked.push(at);
        if root.join(at).join("package.json").is_file() {
            break Some(at.to_string());
        }
        dir = parent(at);
    };
    for at in looked {
        known.insert(at.to_string(), found.clone());
    }
    found
}

/// The directory `path` is in, `""` for the root; `None` above the root.
fn parent(path: &str) -> Option<&str> {
    if path.is_empty() {
        return None;
    }
    Some(path.rsplit_once('/').map_or("", |(dir, _)| dir))
}
