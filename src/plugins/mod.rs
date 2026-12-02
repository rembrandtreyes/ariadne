pub mod registry;

#[cfg(feature = "plugins")]
pub mod host;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use crate::parse::types::ParseResult;

/// The parsers that plugins add to an index, by file extension.
///
/// A plugin reads the files of a language Ariadne has no parser for. Its
/// directory is `.ariadne/plugins` in the repository, then the user's
/// `~/.ariadne/plugins`; the first plugin to claim an extension has it, and
/// an extension a built-in parser reads is never given to a plugin.
///
/// Without the `plugins` feature this is always empty.
#[derive(Default)]
pub struct PluginParsers {
    entries: Vec<Entry>,
    by_extension: HashMap<String, usize>,
}

struct Entry {
    language: String,
    #[cfg(feature = "plugins")]
    plugin: host::LoadedPlugin,
}

impl std::fmt::Debug for PluginParsers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut extensions: Vec<(&String, &str)> = self
            .by_extension
            .iter()
            .map(|(ext, &entry)| (ext, self.entries[entry].language.as_str()))
            .collect();
        extensions.sort();
        f.debug_struct("PluginParsers")
            .field("extensions", &extensions)
            .finish()
    }
}

/// The `.wasm` files of a repository's and the user's plugin directories,
/// the repository's first, each directory in name order.
fn plugin_files(root: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![root.join(".ariadne/plugins")];
    if let Some(home) = home_dir() {
        dirs.push(home.join(".ariadne/plugins"));
    }
    let mut files = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut found: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("wasm"))
            .collect();
        found.sort();
        files.extend(found);
    }
    files
}

impl PluginParsers {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Load the plugins that apply to `root`. A plugin that cannot be
    /// loaded is reported and left out: an index is still built.
    pub fn load(root: &Path) -> Self {
        let files = plugin_files(root);
        if files.is_empty() {
            return Self::default();
        }
        Self::load_files(&files)
    }

    #[cfg(not(feature = "plugins"))]
    fn load_files(files: &[PathBuf]) -> Self {
        tracing::warn!(
            count = files.len(),
            "Parser plugins are installed, but this build of ariadne has no plugin runtime \
             (build with `--features plugins`); the files they read are not indexed"
        );
        Self::default()
    }

    #[cfg(feature = "plugins")]
    fn load_files(files: &[PathBuf]) -> Self {
        let mut parsers = Self::default();
        let host = match host::WasmPluginHost::new() {
            Ok(host) => host,
            Err(error) => {
                tracing::warn!(error = %error, "Plugin runtime failed to start; plugins ignored");
                return parsers;
            }
        };
        for file in files {
            let loaded = host
                .load_plugin(file)
                .and_then(|plugin| plugin.get_info().map(|info| (plugin, info)));
            let (plugin, info) = match loaded {
                Ok(loaded) => loaded,
                Err(error) => {
                    tracing::warn!(plugin = %file.display(), error = %format!("{error:#}"), "Plugin not loaded");
                    continue;
                }
            };
            let entry = parsers.entries.len();
            let mut claimed = false;
            for extension in &info.extensions {
                let extension = extension.trim_start_matches('.').to_lowercase();
                let built_in = crate::parse::types::Language::from_extension(&extension);
                if extension.is_empty() || built_in.is_some() {
                    continue;
                }
                if let std::collections::hash_map::Entry::Vacant(slot) =
                    parsers.by_extension.entry(extension)
                {
                    slot.insert(entry);
                    claimed = true;
                }
            }
            if claimed {
                parsers.entries.push(Entry {
                    language: info.name,
                    plugin,
                });
            }
        }
        parsers
    }

    fn entry_for(&self, path: &Path) -> Option<&Entry> {
        let extension = path.extension()?.to_str()?.to_lowercase();
        self.by_extension
            .get(&extension)
            .map(|&entry| &self.entries[entry])
    }

    /// The language a plugin reads this file as, if one does.
    pub fn language_for(&self, path: &Path) -> Option<&str> {
        self.entry_for(path).map(|entry| entry.language.as_str())
    }

    /// Parse a file with the plugin that reads it. `None` when none does.
    pub fn parse(&self, path: &Path, source: &str) -> Option<anyhow::Result<ParseResult>> {
        let entry = self.entry_for(path)?;
        Some(Self::run(entry, path, source))
    }

    #[cfg(not(feature = "plugins"))]
    fn run(_entry: &Entry, _path: &Path, _source: &str) -> anyhow::Result<ParseResult> {
        anyhow::bail!("this build of ariadne has no plugin runtime")
    }

    #[cfg(feature = "plugins")]
    fn run(entry: &Entry, path: &Path, source: &str) -> anyhow::Result<ParseResult> {
        use crate::parse::types::{ParsedCall, ParsedImport, ParsedSymbol, SymbolKind};

        let parsed = entry.plugin.parse_file(source, &path.to_string_lossy())?;
        let kind = |name: &str| match name {
            "method" => SymbolKind::Method,
            "class" => SymbolKind::Class,
            "interface" => SymbolKind::Interface,
            "module" => SymbolKind::Module,
            "variable" => SymbolKind::Variable,
            "constant" => SymbolKind::Constant,
            "type_alias" => SymbolKind::TypeAlias,
            "enum" => SymbolKind::Enum,
            "trait" => SymbolKind::Trait,
            _ => SymbolKind::Function,
        };
        Ok(ParseResult {
            symbols: parsed
                .symbols
                .into_iter()
                .map(|s| ParsedSymbol {
                    kind: kind(&s.kind),
                    name: s.name,
                    qualified_name: s.qualified_name,
                    line_start: s.line_start,
                    line_end: s.line_end.max(s.line_start),
                    is_exported: s.is_exported,
                    signature: s.signature,
                    decorators: s.decorators,
                    parent_name: s.parent_name,
                    parent_index: None,
                    facts: Default::default(),
                })
                .collect(),
            imports: parsed
                .imports
                .into_iter()
                .map(|i| ParsedImport {
                    imported_name: i.imported_name,
                    module_path: i.module_path,
                    line: i.line,
                    is_external: i.is_external,
                    original_name: None,
                    kind: crate::parse::types::ImportKind::Named,
                })
                .collect(),
            calls: parsed
                .calls
                .into_iter()
                .map(|c| ParsedCall {
                    caller_name: c.caller_name,
                    callee_name: c.callee_name,
                    line: c.line,
                    col: None,
                    form: Default::default(),
                    qualifier: None,
                    receiver: None,
                    receiver_type: None,
                    caller_index: None,
                    module: Vec::new(),
                    arg_count: None,
                })
                .collect(),
            ..ParseResult::default()
        })
    }
}

/// The plugins that apply to a repository, loaded once per process: a
/// plugin is compiled when it is loaded, and a server re-indexes single
/// files many times.
pub fn for_root(root: &Path) -> Arc<PluginParsers> {
    static LOADED: OnceLock<Mutex<HashMap<PathBuf, Arc<PluginParsers>>>> = OnceLock::new();
    let mut loaded = LOADED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    loaded
        .entry(root.to_path_buf())
        .or_insert_with(|| Arc::new(PluginParsers::load(root)))
        .clone()
}

/// Plugin metadata describing a discovered parser plugin.
#[derive(Debug, Clone)]
pub struct PluginInfo {
    pub name: String,
    pub extensions: Vec<String>,
    pub version: String,
    pub path: PathBuf,
}

/// Get the plugin directories in priority order.
pub fn plugin_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();

    // 1. Repo-local plugins
    dirs.push(PathBuf::from(".ariadne/plugins"));

    // 2. User-global plugins
    if let Some(home) = home_dir() {
        dirs.push(home.join(".ariadne/plugins"));
    }

    dirs
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// Return the global plugin directory (~/.ariadne/plugins), creating it if needed.
fn global_plugin_dir() -> anyhow::Result<PathBuf> {
    let home = home_dir().ok_or_else(|| anyhow::anyhow!("Could not determine home directory"))?;
    let dir = home.join(".ariadne/plugins");
    if !dir.exists() {
        std::fs::create_dir_all(&dir)?;
    }
    Ok(dir)
}

/// Install a plugin from a local .wasm file path.
///
/// Validates the file extension, copies to ~/.ariadne/plugins/,
/// and returns the installed path.
pub fn install_plugin(wasm_path: &Path) -> anyhow::Result<PathBuf> {
    // Validate it's a .wasm file
    match wasm_path.extension().and_then(|e| e.to_str()) {
        Some("wasm") => {}
        _ => anyhow::bail!(
            "Plugin file must have a .wasm extension: {}",
            wasm_path.display()
        ),
    }

    if !wasm_path.exists() {
        anyhow::bail!("Plugin file not found: {}", wasm_path.display());
    }

    // Reject symlinks to prevent following links to unintended files
    let metadata = std::fs::symlink_metadata(wasm_path)?;
    if metadata.file_type().is_symlink() {
        anyhow::bail!(
            "Symlinks are not supported for plugin installation: {}",
            wasm_path.display()
        );
    }

    let file_name = wasm_path
        .file_name()
        .ok_or_else(|| anyhow::anyhow!("Invalid file path: {}", wasm_path.display()))?;

    let dest_dir = global_plugin_dir()?;
    let dest = dest_dir.join(file_name);

    std::fs::copy(wasm_path, &dest)?;

    Ok(dest)
}

/// Initialize a new plugin scaffold directory.
///
/// Creates the directory structure:
///   ariadne-{name}/
///   ├── Cargo.toml
///   ├── src/lib.rs
///   ├── wit/ariadne-plugin.wit
///   └── README.md
///
/// The scaffold builds as it is and reports nothing for any file.
pub fn init_plugin(name: &str, output_dir: &Path) -> anyhow::Result<()> {
    if output_dir.exists() {
        anyhow::bail!("Directory already exists: {}", output_dir.display());
    }
    std::fs::create_dir_all(output_dir.join("src"))?;
    std::fs::create_dir_all(output_dir.join("wit"))?;

    let underscored = name.replace('-', "_");
    let fill = |template: &str| {
        template
            .replace("{name}", name)
            .replace("{name_underscore}", &underscored)
    };
    std::fs::write(output_dir.join("Cargo.toml"), fill(SCAFFOLD_MANIFEST))?;
    std::fs::write(output_dir.join("src/lib.rs"), fill(SCAFFOLD_LIB))?;
    std::fs::write(
        output_dir.join("wit/ariadne-plugin.wit"),
        include_str!("wit/ariadne-plugin.wit"),
    )?;
    std::fs::write(output_dir.join("README.md"), fill(SCAFFOLD_README))?;
    Ok(())
}

const SCAFFOLD_MANIFEST: &str = r#"[package]
name = "ariadne-{name}"
version = "0.1.0"
edition = "2021"
description = "Ariadne parser plugin for {name}"
publish = false

[lib]
crate-type = ["cdylib"]

[dependencies]
wit-bindgen = { version = "0.36", default-features = false, features = ["macros", "realloc"] }

[profile.release]
opt-level = "s"
lto = true
strip = true

[workspace]
"#;

const SCAFFOLD_LIB: &str = r#"//! Ariadne parser plugin for {name}.
//!
//! Build:   cargo build --release --target wasm32-unknown-unknown
//! Install: ariadne plugin install target/wasm32-unknown-unknown/release/ariadne_{name_underscore}.wasm

wit_bindgen::generate!({
    world: "ariadne-plugin",
    path: "wit",
});

use exports::ariadne::plugin::language_parser::{Guest, LanguageInfo, ParseResult};

struct Plugin;

export!(Plugin);

impl Guest for Plugin {
    /// The language and the file extensions this plugin reads.
    fn get_info() -> LanguageInfo {
        LanguageInfo {
            name: "{name}".to_string(),
            extensions: vec![".{name}".to_string()],
            version: env!("CARGO_PKG_VERSION").to_string(),
        }
    }

    /// One file's text in; the symbols, imports and calls found in it out.
    fn parse_file(_source: String, _file_path: String) -> ParseResult {
        ParseResult {
            symbols: Vec::new(),
            imports: Vec::new(),
            calls: Vec::new(),
            api_endpoints: Vec::new(),
            api_calls: Vec::new(),
        }
    }
}
"#;

const SCAFFOLD_README: &str = r#"# ariadne-{name}

An Ariadne parser plugin for **{name}**.

```bash
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown
ariadne plugin install target/wasm32-unknown-unknown/release/ariadne_{name_underscore}.wasm
```

`wit/ariadne-plugin.wit` is the interface the plugin implements. Ariadne
has to be built with `--features plugins` to load it.
"#;

/// Remove a plugin by name.
///
/// Searches ~/.ariadne/plugins/ for a matching .wasm file and deletes it.
pub fn remove_plugin(name: &str) -> anyhow::Result<()> {
    if name.contains('/') || name.contains('\\') || name.contains("..") {
        anyhow::bail!("Plugin name must not contain path separators or '..'");
    }

    let dir = global_plugin_dir()?;

    // Try exact match first: {name}.wasm
    let exact = dir.join(format!("{}.wasm", name));
    if exact.exists() {
        std::fs::remove_file(&exact)?;
        return Ok(());
    }

    // Try with ariadne- prefix: ariadne-{name}.wasm
    let prefixed = dir.join(format!("ariadne-{}.wasm", name));
    if prefixed.exists() {
        std::fs::remove_file(&prefixed)?;
        return Ok(());
    }

    anyhow::bail!(
        "Plugin not found: {}. Looked for {}.wasm and ariadne-{}.wasm in {}",
        name,
        name,
        name,
        dir.display()
    )
}
