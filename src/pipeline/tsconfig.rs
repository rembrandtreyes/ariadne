//! Module aliases from `tsconfig.json` and `jsconfig.json`.
//!
//! An import such as `@/lib/x` is resolved through the `paths` and `baseUrl`
//! of the config that governs the importing file: the nearest
//! `tsconfig.json` (or `jsconfig.json`) in its directory or above it, with
//! what it `extends`. Configs are JSON with comments and trailing commas,
//! as `tsc --init` and the frameworks write them.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

/// Configs followed through `extends` or `references` before giving up.
const MAX_CHAIN: usize = 8;

/// The aliases one config gives, most specific first: a pattern and the
/// path it stands for, from the repository root. A `baseUrl` is the
/// pattern `*`, tried last.
pub type Aliases = Vec<(String, String)>;

/// `paths` as written: each pattern with its targets, in order.
type PathMap = Vec<(String, Vec<String>)>;

/// What one config file says about module resolution, before what it
/// inherits is merged in.
#[derive(Debug, Default, Clone)]
struct Options {
    /// `baseUrl`, from the repository root.
    base_url: Option<String>,
    /// `paths`, and the directory (from the repository root) its targets
    /// are relative to when no `baseUrl` is set: the declaring config's.
    paths: Option<(PathMap, String)>,
}

/// The configs of one repository, read as they are asked for.
pub struct TsConfigs {
    root: PathBuf,
    /// Directory (from the root) to the aliases of the config governing it.
    by_dir: HashMap<String, Option<std::rc::Rc<Aliases>>>,
    /// Config file to its merged options.
    by_file: HashMap<PathBuf, Option<Options>>,
}

impl TsConfigs {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            by_dir: HashMap::new(),
            by_file: HashMap::new(),
        }
    }

    /// The aliases that apply to a file, by its path from the root.
    pub fn for_file(&mut self, path: &str) -> std::rc::Rc<Aliases> {
        let dir = match path.rfind('/') {
            Some(at) => &path[..at],
            None => "",
        };
        self.for_dir(dir)
            .unwrap_or_else(|| std::rc::Rc::new(Vec::new()))
    }

    fn for_dir(&mut self, dir: &str) -> Option<std::rc::Rc<Aliases>> {
        if let Some(found) = self.by_dir.get(dir) {
            return found.clone();
        }
        let here = self.root.join(dir);
        let mut found = None;
        for name in ["tsconfig.json", "jsconfig.json"] {
            let config = here.join(name);
            if config.is_file() {
                found = self.governing(&config).map(std::rc::Rc::new);
                break;
            }
        }
        if found.is_none() && !dir.is_empty() {
            let parent = match dir.rfind('/') {
                Some(at) => &dir[..at],
                None => "",
            };
            found = self.for_dir(parent);
        }
        self.by_dir.insert(dir.to_string(), found.clone());
        found
    }

    /// The aliases of the config at `path`. A config that sets no aliases
    /// itself but lists project `references` (a solution config, as Vite
    /// writes) takes those of the first reference that does.
    fn governing(&mut self, path: &Path) -> Option<Aliases> {
        let options = self.options(path, 0)?;
        let aliases = aliases_of(&options);
        if !aliases.is_empty() {
            return Some(aliases);
        }
        let dir = path.parent()?.to_path_buf();
        for reference in references(&read_jsonc(path)?) {
            let mut target = dir.join(reference);
            if target.is_dir() {
                target = target.join("tsconfig.json");
            }
            if let Some(options) = self.options(&target, 1) {
                let aliases = aliases_of(&options);
                if !aliases.is_empty() {
                    return Some(aliases);
                }
            }
        }
        Some(Vec::new())
    }

    /// A config's options merged over what it extends.
    fn options(&mut self, path: &Path, depth: usize) -> Option<Options> {
        if depth > MAX_CHAIN {
            return None;
        }
        let key = normalize(path);
        if let Some(cached) = self.by_file.get(&key) {
            return cached.clone();
        }
        // Mark the file while it is read, so a config that extends itself
        // ends the chain.
        self.by_file.insert(key.clone(), None);
        let merged = self.read_options(&key, depth);
        self.by_file.insert(key, merged.clone());
        merged
    }

    fn read_options(&mut self, path: &Path, depth: usize) -> Option<Options> {
        let json = read_jsonc(path)?;
        let dir = path.parent()?.to_path_buf();
        let mut merged = Options::default();
        let extends: Vec<String> = match json.get("extends") {
            Some(serde_json::Value::String(one)) => vec![one.clone()],
            Some(serde_json::Value::Array(many)) => many
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
            _ => Vec::new(),
        };
        for parent in extends {
            let Some(parent) = self.extended(&dir, &parent) else {
                continue;
            };
            if let Some(inherited) = self.options(&parent, depth + 1) {
                if inherited.base_url.is_some() {
                    merged.base_url = inherited.base_url;
                }
                if inherited.paths.is_some() {
                    merged.paths = inherited.paths;
                }
            }
        }
        let compiler = json.get("compilerOptions");
        if let Some(base) = compiler
            .and_then(|c| c.get("baseUrl"))
            .and_then(|v| v.as_str())
        {
            merged.base_url = self.relative_to_root(&dir.join(base));
        }
        if let Some(serde_json::Value::Object(paths)) = compiler.and_then(|c| c.get("paths")) {
            let entries = paths
                .iter()
                .map(|(pattern, targets)| {
                    let targets = targets
                        .as_array()
                        .map(|list| {
                            list.iter()
                                .filter_map(|t| t.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    (pattern.clone(), targets)
                })
                .collect();
            let declared_in = self.relative_to_root(&dir).unwrap_or_default();
            merged.paths = Some((entries, declared_in));
        }
        Some(merged)
    }

    /// The file an `extends` names: a path relative to the config, or a
    /// package's config when its `node_modules` is on disk.
    fn extended(&self, dir: &Path, name: &str) -> Option<PathBuf> {
        let with_json = |p: PathBuf| -> Option<PathBuf> {
            if p.is_file() {
                return Some(p);
            }
            let json = PathBuf::from(format!("{}.json", p.display()));
            if json.is_file() {
                return Some(json);
            }
            let inner = p.join("tsconfig.json");
            inner.is_file().then_some(inner)
        };
        if name.starts_with('.') || Path::new(name).is_absolute() {
            return with_json(dir.join(name));
        }
        dir.ancestors()
            .take_while(|a| a.starts_with(&self.root))
            .find_map(|a| with_json(a.join("node_modules").join(name)))
    }

    /// A path from the repository root, with forward slashes; `None` when
    /// it leads outside the repository.
    fn relative_to_root(&self, path: &Path) -> Option<String> {
        let path = normalize(path);
        let inside = path.strip_prefix(normalize(&self.root)).ok()?;
        Some(super::slash_path(inside))
    }
}

/// The aliases a merged config gives, most specific pattern first.
fn aliases_of(options: &Options) -> Aliases {
    let mut aliases = Vec::new();
    if let Some((paths, declared_in)) = &options.paths {
        let base = options.base_url.as_deref().unwrap_or(declared_in);
        let mut patterns: Vec<&(String, Vec<String>)> = paths.iter().collect();
        // The longest prefix before `*` is the most specific (TypeScript
        // picks it); a stable sort keeps the targets of one pattern in order.
        patterns.sort_by_key(|(pattern, _)| {
            std::cmp::Reverse(pattern.find('*').unwrap_or(pattern.len() + 1))
        });
        for (pattern, targets) in patterns {
            for target in targets {
                aliases.push((pattern.clone(), join(base, target)));
            }
        }
    }
    if let Some(base) = &options.base_url {
        // `baseUrl` alone makes `components/x` mean `<baseUrl>/components/x`.
        aliases.push(("*".to_string(), join(base, "*")));
    }
    aliases
}

/// `target` under `base`, both from the root, without `./` or `..`.
fn join(base: &str, target: &str) -> String {
    let joined = if base.is_empty() {
        PathBuf::from(target)
    } else {
        Path::new(base).join(target)
    };
    super::slash_path(&normalize(&joined))
}

fn references(json: &serde_json::Value) -> Vec<String> {
    json.get("references")
        .and_then(|r| r.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|r| r.get("path").and_then(|p| p.as_str()).map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// `.` and `..` taken out without asking the filesystem.
fn normalize(path: &Path) -> PathBuf {
    let mut out: Vec<Component> = Vec::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir if matches!(out.last(), Some(Component::Normal(_))) => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out.iter().collect()
}

fn read_jsonc(path: &Path) -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&strip_jsonc(&text)).ok()
}

/// JSON with comments and trailing commas made plain JSON. Comments become
/// spaces, so an error still points where it was.
pub fn strip_jsonc(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut in_string = false;
    // Where the last comma outside a string was written, while only
    // whitespace and comments have followed it.
    let mut pending_comma: Option<usize> = None;
    while i < bytes.len() {
        let c = bytes[i];
        if in_string {
            let len = utf8_len(c);
            out.push_str(&text[i..i + len]);
            if c == b'\\' && i + 1 < bytes.len() {
                let next = utf8_len(bytes[i + 1]);
                out.push_str(&text[i + 1..i + 1 + next]);
                i += 1 + next;
                continue;
            }
            if c == b'"' {
                in_string = false;
            }
            i += len;
            continue;
        }
        match c {
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    out.push(' ');
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                out.push_str("  ");
                i += 2;
                while i < bytes.len() && !(bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/')) {
                    out.push(if bytes[i] == b'\n' { '\n' } else { ' ' });
                    i += 1;
                }
                if i < bytes.len() {
                    out.push_str("  ");
                    i += 2;
                }
            }
            b'}' | b']' => {
                if let Some(at) = pending_comma.take() {
                    out.replace_range(at..at + 1, " ");
                }
                out.push(c as char);
                i += 1;
            }
            b',' => {
                pending_comma = Some(out.len());
                out.push(',');
                i += 1;
            }
            b'"' => {
                pending_comma = None;
                in_string = true;
                out.push('"');
                i += 1;
            }
            _ => {
                if !c.is_ascii_whitespace() {
                    pending_comma = None;
                }
                let len = utf8_len(c);
                out.push_str(&text[i..i + len]);
                i += len;
            }
        }
    }
    out
}

fn utf8_len(first: u8) -> usize {
    match first {
        0x00..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf7 => 4,
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, files: &[(&str, &str)]) {
        for (path, content) in files {
            let full = root.join(path);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(full, content).unwrap();
        }
    }

    #[test]
    fn comments_and_trailing_commas_are_read() {
        let text =
            "{\n  // a comment\n  \"a\": \"//not a comment\", /* block */\n  \"b\": [1, 2,],\n}\n";
        let value: serde_json::Value = serde_json::from_str(&strip_jsonc(text)).unwrap();
        assert_eq!(value["a"], "//not a comment");
        assert_eq!(value["b"], serde_json::json!([1, 2]));
    }

    #[test]
    fn the_nearest_config_governs_and_extends_is_followed() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            &[
                (
                    "tsconfig.base.json",
                    "{ \"compilerOptions\": { \"paths\": { \"@shared/*\": [\"./packages/shared/src/*\"] } } }",
                ),
                (
                    "apps/web/tsconfig.json",
                    "{\n  // the web app\n  \"extends\": \"../../tsconfig.base.json\",\n  \"compilerOptions\": { \"baseUrl\": \".\", \"paths\": { \"@/*\": [\"src/*\"], }, },\n}",
                ),
                ("apps/api/tsconfig.json", "{ \"extends\": \"../../tsconfig.base\" }"),
            ],
        );
        let mut configs = TsConfigs::new(dir.path());
        let web = configs.for_file("apps/web/src/pages/home.tsx");
        assert_eq!(
            *web,
            vec![
                ("@/*".to_string(), "apps/web/src/*".to_string()),
                ("*".to_string(), "apps/web/*".to_string()),
            ],
            "the app's own paths replace the base's"
        );
        let api = configs.for_file("apps/api/src/main.ts");
        assert_eq!(
            *api,
            vec![("@shared/*".to_string(), "packages/shared/src/*".to_string())],
            "paths are relative to the config that declares them"
        );
        assert!(configs.for_file("scripts/build.ts").is_empty());
    }

    #[test]
    fn a_solution_config_takes_the_aliases_of_its_references() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            &[
                (
                    "tsconfig.json",
                    "{ \"files\": [], \"references\": [{ \"path\": \"./tsconfig.node.json\" }, { \"path\": \"./tsconfig.app.json\" }] }",
                ),
                ("tsconfig.node.json", "{ \"include\": [\"vite.config.ts\"] }"),
                (
                    "tsconfig.app.json",
                    "{ \"compilerOptions\": { \"paths\": { \"~/*\": [\"./src/*\"] } } }",
                ),
            ],
        );
        let mut configs = TsConfigs::new(dir.path());
        assert_eq!(
            *configs.for_file("src/main.tsx"),
            vec![("~/*".to_string(), "src/*".to_string())]
        );
    }
}
