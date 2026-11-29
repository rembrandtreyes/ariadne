//! C, C++, Kotlin and Swift files are found and given their language.

use std::fs;

use ariadne::parse::types::Language;
use ariadne::pipeline::discovery::discover;

fn languages_of(files: &[(&str, &str)]) -> Vec<(String, Language)> {
    let dir = tempfile::tempdir().expect("temp dir");
    for (path, content) in files {
        let full = dir.path().join(path);
        fs::create_dir_all(full.parent().expect("parent")).expect("create dir");
        fs::write(full, content).expect("write");
    }
    let config = ariadne::config::repo::load(dir.path()).expect("config");
    let mut found: Vec<(String, Language)> = discover(dir.path(), &config)
        .expect("discover")
        .files
        .iter()
        .map(|f| {
            let relative = f
                .path
                .strip_prefix(dir.path())
                .expect("inside the repository");
            (relative.to_string_lossy().replace('\\', "/"), f.language)
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

#[test]
fn extensions_name_their_language() {
    for (ext, language) in [
        ("c", Language::C),
        ("h", Language::C),
        ("cc", Language::Cpp),
        ("cpp", Language::Cpp),
        ("cxx", Language::Cpp),
        ("hpp", Language::Cpp),
        ("hh", Language::Cpp),
        ("hxx", Language::Cpp),
        ("kt", Language::Kotlin),
        ("kts", Language::Kotlin),
        ("swift", Language::Swift),
    ] {
        assert_eq!(Language::from_extension(ext), Some(language), ".{ext}");
        assert!(language.extensions().contains(&ext), ".{ext}");
    }
    assert_eq!(Language::C.display_name(), "c");
    assert_eq!(Language::Cpp.display_name(), "cpp");
    assert_eq!(Language::Kotlin.display_name(), "kotlin");
    assert_eq!(Language::Swift.display_name(), "swift");
}

#[test]
fn a_header_is_c_in_a_c_repository() {
    let found = languages_of(&[
        ("lib.c", "int f(void) { return 1; }\n"),
        ("lib.h", "int f(void);\n"),
    ]);
    assert_eq!(
        found,
        [
            ("lib.c".to_string(), Language::C),
            ("lib.h".to_string(), Language::C)
        ]
    );
}

#[test]
fn a_header_is_cpp_in_a_repository_with_cpp_sources() {
    let found = languages_of(&[
        (
            "db/table.cc",
            "#include \"table.h\"\nint Table::Size() { return 0; }\n",
        ),
        ("db/table.h", "class Table { public: int Size(); };\n"),
        ("port/atomic.c", "int load(void) { return 0; }\n"),
    ]);
    assert_eq!(
        found,
        [
            ("db/table.cc".to_string(), Language::Cpp),
            ("db/table.h".to_string(), Language::Cpp),
            ("port/atomic.c".to_string(), Language::C),
        ]
    );
}

#[test]
fn every_new_language_has_a_parser_that_accepts_an_empty_file() {
    for language in [
        Language::C,
        Language::Cpp,
        Language::Kotlin,
        Language::Swift,
    ] {
        let parser = ariadne::parse::get_parser(language);
        assert_eq!(parser.language(), language);
        let parsed = parser
            .parse_file("", "empty")
            .expect("an empty file parses");
        assert!(parsed.symbols.is_empty());
        assert_eq!(parsed.syntax_error_count, 0);
    }
}
