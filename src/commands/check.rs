//! `ariadne check`: the verdict of a change, printed.

use std::path::Path;

use crate::analysis::check::{self, Verdict};

/// How the report is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Format {
    /// For a terminal or a pull request comment
    Markdown,
    /// The whole report, for programs
    Json,
    /// SARIF 2.1.0, for code-scanning tools
    Sarif,
}

/// The lowest verdict that makes the command exit non-zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum FailOn {
    Block,
    Warn,
}

/// Print the verdict of the working tree against the base of `range`.
/// Returns whether the command should exit non-zero.
pub fn cmd_check(
    path: Option<&Path>,
    range: &str,
    format: Format,
    fail_on: FailOn,
) -> anyhow::Result<bool> {
    let root = match path {
        Some(path) => path.to_path_buf(),
        None => std::env::current_dir()?,
    };
    let report = check::check_repository(&root, range)?;
    match format {
        Format::Markdown => print!("{}", check::to_markdown(&report)),
        Format::Json => println!("{}", serde_json::to_string_pretty(&report)?),
        Format::Sarif => println!(
            "{}",
            serde_json::to_string_pretty(&check::to_sarif(&report))?
        ),
    }
    Ok(match fail_on {
        FailOn::Block => report.verdict == Verdict::Block,
        FailOn::Warn => report.verdict >= Verdict::Warn,
    })
}
