//! In-memory view of the index that the resolver works on.

use std::collections::HashMap;

use rusqlite::Connection;

use crate::parse::types::{
    CallForm, Language, ParsedBinding, ParsedField, ParsedHeritage, ParsedMacroValue, SymbolFacts,
    TypeExpr,
};

/// Index into `Model::symbols`.
pub type SymId = usize;
/// Index into `Model::files`.
pub type FileIdx = usize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Function,
    Method,
    Class,
    Interface,
    Module,
    Variable,
    Constant,
    TypeAlias,
    Enum,
    Trait,
}

impl Kind {
    fn parse(text: &str) -> Self {
        match text {
            "function" => Self::Function,
            "method" => Self::Method,
            "class" => Self::Class,
            "interface" => Self::Interface,
            "module" => Self::Module,
            "variable" => Self::Variable,
            "constant" => Self::Constant,
            "type_alias" => Self::TypeAlias,
            "enum" => Self::Enum,
            "trait" => Self::Trait,
            _ => Self::Variable,
        }
    }

    /// Functions and methods: what a call can run.
    pub fn is_callable(self) -> bool {
        matches!(self, Self::Function | Self::Method)
    }

    /// Classes, structs, enums, traits, interfaces and aliases.
    pub fn is_type(self) -> bool {
        matches!(
            self,
            Self::Class | Self::Interface | Self::Enum | Self::Trait | Self::TypeAlias
        )
    }
}

#[derive(Debug, Clone)]
pub struct Sym {
    pub id: i64,
    pub file: FileIdx,
    pub name: String,
    pub qualified_name: String,
    pub kind: Kind,
    pub line_start: u32,
    pub line_end: u32,
    /// The definition this one is written inside.
    pub parent: Option<SymId>,
    pub exported: bool,
    pub facts: SymbolFacts,
    /// Decorators and attributes, as the parser recorded them.
    pub decorators: Vec<String>,
}

impl Sym {
    /// A function passed to a test declaration (`it("adds", () => …)`). It
    /// is named by the test's sentence, and is never a name in scope.
    pub fn is_test_callback(&self) -> bool {
        self.decorators
            .iter()
            .any(|d| d == crate::parse::ecma::TEST_CALLBACK)
    }
}

#[derive(Debug, Clone)]
pub struct FileInfo {
    pub id: i64,
    pub path: String,
    pub absolute_path: String,
    pub language: Option<Language>,
    pub service_id: i64,
    pub symbols: Vec<SymId>,
    pub bindings: Vec<ParsedBinding>,
    pub fields: Vec<ParsedField>,
    pub heritage: Vec<ParsedHeritage>,
    /// Values the file's `macro_rules!` macros expand to.
    pub macro_values: Vec<ParsedMacroValue>,
}

#[derive(Debug, Clone)]
pub struct CallRow {
    pub id: i64,
    pub file: FileIdx,
    pub caller: Option<SymId>,
    pub callee_name: String,
    pub line: u32,
    pub form: CallForm,
    pub qualifier: Option<String>,
    pub receiver: Option<String>,
    pub receiver_type: Option<TypeExpr>,
    pub module: Vec<String>,
    /// True when the parser recorded call-site structure (form, qualifier,
    /// receiver). False for parsers that only give a name.
    pub structured: bool,
    /// Number of arguments at the call site, when the parser counted them.
    pub arg_count: Option<u32>,
}

/// One row of the `imports` table, as resolved by the import phase.
#[derive(Debug, Clone)]
pub struct ImportRow {
    /// The row's id in the `imports` table.
    pub id: i64,
    pub imported_name: String,
    pub module_path: String,
    pub resolved_file: Option<FileIdx>,
    pub is_external: bool,
    pub original_name: Option<String>,
    /// The definition it brings in, when one is known.
    pub resolved_symbol: Option<SymId>,
}

pub struct Model {
    pub files: Vec<FileInfo>,
    pub symbols: Vec<Sym>,
    pub calls: Vec<CallRow>,
    pub imports: HashMap<FileIdx, Vec<ImportRow>>,
    pub by_name: HashMap<String, Vec<SymId>>,
    pub file_by_path: HashMap<String, FileIdx>,
    /// Definitions written directly inside another definition, by parent.
    pub children: HashMap<SymId, Vec<SymId>>,
}

fn language_from_name(name: &str) -> Option<Language> {
    Some(match name {
        "python" => Language::Python,
        "javascript" => Language::JavaScript,
        "typescript" => Language::TypeScript,
        "go" => Language::Go,
        "java" => Language::Java,
        "rust" => Language::Rust,
        "csharp" => Language::CSharp,
        "ruby" => Language::Ruby,
        "php" => Language::Php,
        "c" => Language::C,
        "cpp" => Language::Cpp,
        "kotlin" => Language::Kotlin,
        "swift" => Language::Swift,
        _ => return None,
    })
}

impl Model {
    pub fn load(conn: &Connection) -> anyhow::Result<Self> {
        let mut files = Vec::new();
        let mut file_index: HashMap<i64, FileIdx> = HashMap::new();
        let mut file_by_path = HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT id, path, absolute_path, language, service_id FROM files ORDER BY id",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, i64>(4)?,
                ))
            })?;
            for row in rows {
                let (id, path, absolute_path, language, service_id) = row?;
                file_index.insert(id, files.len());
                file_by_path.insert(path.clone(), files.len());
                files.push(FileInfo {
                    id,
                    path,
                    absolute_path,
                    language: language_from_name(&language),
                    service_id,
                    symbols: Vec::new(),
                    bindings: Vec::new(),
                    fields: Vec::new(),
                    heritage: Vec::new(),
                    macro_values: Vec::new(),
                });
            }
        }

        {
            #[derive(serde::Deserialize, Default)]
            struct MacroValues {
                #[serde(default)]
                values: Vec<ParsedMacroValue>,
            }
            let mut stmt = conn.prepare(
                "SELECT file_id, fields, bindings, heritage, COALESCE(macros, '{}') FROM file_facts",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })?;
            for row in rows {
                let (file_id, fields, bindings, heritage, macros) = row?;
                let Some(&idx) = file_index.get(&file_id) else {
                    continue;
                };
                files[idx].fields = serde_json::from_str(&fields).unwrap_or_default();
                files[idx].bindings = serde_json::from_str(&bindings).unwrap_or_default();
                files[idx].heritage = serde_json::from_str(&heritage).unwrap_or_default();
                files[idx].macro_values = serde_json::from_str::<MacroValues>(&macros)
                    .unwrap_or_default()
                    .values;
            }
        }

        let mut symbols: Vec<Sym> = Vec::new();
        let mut symbol_index: HashMap<i64, SymId> = HashMap::new();
        let mut parents: Vec<Option<i64>> = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT id, file_id, name, kind, line_start, line_end, parent_symbol_id,
                        is_exported, facts, decorators, qualified_name
                 FROM symbols ORDER BY id",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, u32>(4)?,
                    row.get::<_, u32>(5)?,
                    row.get::<_, Option<i64>>(6)?,
                    row.get::<_, Option<bool>>(7)?,
                    row.get::<_, Option<String>>(8)?,
                    row.get::<_, Option<String>>(9)?,
                    row.get::<_, String>(10)?,
                ))
            })?;
            for row in rows {
                let (
                    id,
                    file_id,
                    name,
                    kind,
                    line_start,
                    line_end,
                    parent,
                    exported,
                    facts,
                    decorators,
                    qualified_name,
                ) = row?;
                let Some(&file) = file_index.get(&file_id) else {
                    continue;
                };
                let facts = facts
                    .and_then(|f| serde_json::from_str(&f).ok())
                    .unwrap_or_default();
                symbol_index.insert(id, symbols.len());
                files[file].symbols.push(symbols.len());
                parents.push(parent);
                symbols.push(Sym {
                    id,
                    file,
                    name,
                    qualified_name,
                    kind: Kind::parse(&kind),
                    line_start,
                    line_end,
                    parent: None,
                    exported: exported.unwrap_or(false),
                    facts,
                    decorators: decorators
                        .and_then(|d| serde_json::from_str(&d).ok())
                        .unwrap_or_default(),
                });
            }
        }
        let mut children: HashMap<SymId, Vec<SymId>> = HashMap::new();
        for (idx, parent) in parents.into_iter().enumerate() {
            if let Some(parent) = parent.and_then(|p| symbol_index.get(&p)).copied() {
                symbols[idx].parent = Some(parent);
                children.entry(parent).or_default().push(idx);
            }
        }

        let mut by_name: HashMap<String, Vec<SymId>> = HashMap::new();
        for (idx, sym) in symbols.iter().enumerate() {
            by_name.entry(sym.name.clone()).or_default().push(idx);
        }

        let mut calls = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT id, file_id, caller_symbol_id, callee_name, line, form, qualifier,
                        receiver, receiver_type, module, col, arg_count
                 FROM calls WHERE site_id IS NULL ORDER BY id",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, u32>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, Option<String>>(7)?,
                    row.get::<_, Option<String>>(8)?,
                    row.get::<_, Option<String>>(9)?,
                    row.get::<_, Option<i64>>(10)?,
                    row.get::<_, Option<u32>>(11)?,
                ))
            })?;
            for row in rows {
                let (
                    id,
                    file_id,
                    caller,
                    callee_name,
                    line,
                    form,
                    qualifier,
                    receiver,
                    rt,
                    module,
                    col,
                    arg_count,
                ) = row?;
                let Some(&file) = file_index.get(&file_id) else {
                    continue;
                };
                calls.push(CallRow {
                    id,
                    file,
                    caller: caller.and_then(|c| symbol_index.get(&c)).copied(),
                    callee_name,
                    line,
                    form: CallForm::parse(form.as_deref().unwrap_or("free")),
                    qualifier,
                    receiver,
                    receiver_type: rt.and_then(|t| serde_json::from_str(&t).ok()),
                    module: module
                        .map(|m| m.split("::").map(str::to_string).collect())
                        .unwrap_or_default(),
                    structured: col.is_some(),
                    arg_count,
                });
            }
        }

        let mut imports: HashMap<FileIdx, Vec<ImportRow>> = HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT file_id, imported_name, module_path, resolved_file_id, is_external,
                        original_name, id, resolved_symbol_id
                 FROM imports ORDER BY id",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    (
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, Option<i64>>(3)?,
                        row.get::<_, Option<bool>>(4)?,
                        row.get::<_, Option<String>>(5)?,
                    ),
                    row.get::<_, i64>(6)?,
                    row.get::<_, Option<i64>>(7)?,
                ))
            })?;
            for row in rows {
                let (
                    (file_id, imported_name, module_path, resolved, is_external, original_name),
                    id,
                    resolved_symbol,
                ) = row?;
                let Some(&file) = file_index.get(&file_id) else {
                    continue;
                };
                imports.entry(file).or_default().push(ImportRow {
                    id,
                    imported_name,
                    module_path,
                    resolved_file: resolved.and_then(|r| file_index.get(&r)).copied(),
                    is_external: is_external.unwrap_or(false),
                    original_name,
                    resolved_symbol: resolved_symbol.and_then(|s| symbol_index.get(&s)).copied(),
                });
            }
        }

        Ok(Self {
            files,
            symbols,
            calls,
            imports,
            by_name,
            file_by_path,
            children,
        })
    }

    pub fn language_of(&self, sym: SymId) -> Option<Language> {
        self.files[self.symbols[sym].file].language
    }

    /// The innermost enclosing symbol of the given kind test, starting at
    /// `sym` itself.
    pub fn enclosing(&self, sym: SymId, test: impl Fn(Kind) -> bool) -> Option<SymId> {
        let mut current = Some(sym);
        let mut guard = 0;
        while let Some(id) = current {
            if test(self.symbols[id].kind) {
                return Some(id);
            }
            current = self.symbols[id].parent;
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        None
    }
}
