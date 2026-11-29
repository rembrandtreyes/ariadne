//! Python module lookup: which file `import a.b` or `from ..pkg import x`
//! names, following the interpreter's rules as far as the file tree shows.

use std::collections::HashSet;
use std::path::Path;

/// A module found in the repository.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PyModule {
    /// `name.py`, or the `__init__.py` of a package.
    File(String),
    /// A directory without `__init__.py` that holds Python files
    /// (a namespace package).
    Dir(String),
}

pub struct PyIndex {
    files: HashSet<String>,
    dirs: HashSet<String>,
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map(|(dir, _)| dir).unwrap_or("")
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

impl PyIndex {
    pub fn new<'a>(paths: impl Iterator<Item = &'a str>) -> Self {
        let mut files = HashSet::new();
        let mut dirs = HashSet::new();
        for path in paths {
            if !path.ends_with(".py") {
                continue;
            }
            files.insert(path.to_string());
            let mut dir = parent(path);
            loop {
                if !dirs.insert(dir.to_string()) || dir.is_empty() {
                    break;
                }
                dir = parent(dir);
            }
        }
        dirs.insert(String::new());
        Self { files, dirs }
    }

    /// The module at a path below a root directory.
    fn at(&self, base: &str) -> Option<PyModule> {
        let file = format!("{base}.py");
        if self.files.contains(&file) {
            return Some(PyModule::File(file));
        }
        let init = join(base, "__init__.py");
        if self.files.contains(&init) {
            return Some(PyModule::File(init));
        }
        (!base.is_empty() && self.dirs.contains(base)).then(|| PyModule::Dir(base.to_string()))
    }

    /// The directory whose children are the module's submodules.
    fn package_dir(module: &PyModule) -> Option<String> {
        match module {
            PyModule::Dir(dir) => Some(dir.clone()),
            PyModule::File(path) if path.ends_with("__init__.py") => Some(parent(path).to_string()),
            PyModule::File(_) => None,
        }
    }

    pub fn submodule(&self, module: &PyModule, name: &str) -> Option<PyModule> {
        let dir = Self::package_dir(module)?;
        self.at(&join(&dir, name))
    }

    /// Directories the interpreter would search for an absolute import made
    /// by `importer`, most specific first: the script's own directory, the
    /// root of the package it belongs to, that root's ancestors, and `src`.
    fn roots(&self, importer: &str) -> Vec<String> {
        let mut roots: Vec<String> = Vec::new();
        let push = |root: String, roots: &mut Vec<String>| {
            if !roots.contains(&root) {
                roots.push(root);
            }
        };
        let own = parent(importer).to_string();
        push(own.clone(), &mut roots);
        // Leave the package: walk up while the directory is a package.
        let mut dir = own;
        while !dir.is_empty() && self.files.contains(&join(&dir, "__init__.py")) {
            dir = parent(&dir).to_string();
        }
        push(dir.clone(), &mut roots);
        while !dir.is_empty() {
            dir = parent(&dir).to_string();
            push(dir.clone(), &mut roots);
        }
        push("src".to_string(), &mut roots);
        push("lib".to_string(), &mut roots);
        roots
    }

    /// Resolve an import path as written. A first segment with leading dots
    /// is relative: `.` is the importer's package, `..` its parent.
    pub fn resolve(&self, importer: &str, segments: &[String]) -> Option<PyModule> {
        let first = segments.first()?;
        let dots = first.chars().take_while(|c| *c == '.').count();
        if dots > 0 {
            let mut dir = parent(importer).to_string();
            for _ in 1..dots {
                dir = parent(&dir).to_string();
            }
            let mut names: Vec<&str> = Vec::new();
            let head = &first[dots..];
            if !head.is_empty() {
                names.push(head);
            }
            names.extend(segments[1..].iter().map(String::as_str));
            if names.is_empty() {
                return self
                    .at(&dir)
                    .or_else(|| self.dirs.contains(&dir).then(|| PyModule::Dir(dir.clone())));
            }
            let mut base = dir;
            for name in names {
                base = join(&base, name);
            }
            return self.at(&base);
        }
        for root in self.roots(importer) {
            let mut base = root;
            for name in segments {
                base = join(&base, name);
            }
            if let Some(found) = self.at(&base) {
                return Some(found);
            }
        }
        None
    }

    /// Resolve a dotted module string such as `..pkg.mod` or `a.b`.
    pub fn resolve_dotted(&self, importer: &str, module: &str) -> Option<PyModule> {
        let dots = module.chars().take_while(|c| *c == '.').count();
        let rest = &module[dots..];
        let mut segments: Vec<String> = Vec::new();
        let mut parts = rest.split('.').filter(|p| !p.is_empty());
        match parts.next() {
            Some(first) => segments.push(format!("{}{}", ".".repeat(dots), first)),
            None if dots > 0 => segments.push(".".repeat(dots)),
            None => return None,
        }
        segments.extend(parts.map(str::to_string));
        self.resolve(importer, &segments)
    }
}

/// The file that stands for a module in file-level dependency edges.
pub fn module_file(module: &PyModule) -> Option<&str> {
    match module {
        PyModule::File(path) => Some(path),
        PyModule::Dir(_) => None,
    }
}

/// True when `path` is a Python source file.
pub fn is_python(path: &str) -> bool {
    Path::new(path).extension().and_then(|e| e.to_str()) == Some("py")
}
