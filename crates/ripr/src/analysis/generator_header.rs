//! Changed TypeScript/JavaScript and Python files whose first lines say a
//! generator wrote them (#17522).
//!
//! The preview adapters recognize generated files by name only
//! (`*.generated.*`, `_pb2.py`, `__generated__/`). Checked-in protobuf-ts,
//! ts-proto, Apollo, gRPC and protoc output often has an ordinary name, so
//! its regeneration became "no test path" findings asking for tests of
//! generator output. The Rust adapter already reads the same kind of header
//! (#4746); this is the preview-language counterpart, applied once at diff
//! intake for enabled preview languages.
//!
//! A Django migration that `makemigrations` wrote and nobody extended counts
//! too (#21454, `django_migration.rs`).
//!
//! The header is read through the committed-source overlay, so a
//! committed-history check classifies the bytes it analyzes. These skips are
//! built-in heuristics the operator did not ask for, so they are disclosed as
//! a `language_scope_unsupported` limitation, never as requested scope.

mod django_migration;

use crate::analysis::committed_source::{self, CommittedSourceRead};
use crate::analysis::diff::ChangedFile;
use crate::analysis::language::{LanguageId, route};
use std::io::BufRead;
use std::path::Path;

/// Lines searched for a marker: rustfmt's and the Rust adapter's window.
const HEADER_LINES: usize = 5;
/// Bytes read at most, so a minified first line cannot cost a full read.
const HEADER_BYTES: u64 = 64 * 1024;

/// Whether `line` is a comment carrying a generator's own marker:
/// `@generated` (protobuf-ts, Apollo, Relay, Meta's convention), or
/// `generated` together with `DO NOT EDIT` (protoc, ts-proto, gRPC, the Go
/// convention). A code line that merely mentions either is not a header.
pub(crate) fn is_generator_header_line(line: &str) -> bool {
    let line = line.trim_start();
    let is_comment = line.starts_with("//")
        || line.starts_with("/*")
        || line.starts_with('*')
        || line.starts_with('#');
    if !is_comment {
        return false;
    }
    let lower = line.to_ascii_lowercase();
    line.contains("@generated") || (lower.contains("generated") && lower.contains("do not edit"))
}

pub(crate) fn has_generator_header(reader: impl BufRead) -> bool {
    reader
        .take(HEADER_BYTES)
        .split(b'\n')
        .take(HEADER_LINES)
        .map_while(Result::ok)
        .any(|line| is_generator_header_line(&String::from_utf8_lossy(&line)))
}

/// Whether `accepts` holds for the bytes ripr would analyze for `relative`.
fn source_satisfies(
    root: &Path,
    relative: &Path,
    accepts: impl Fn(&mut dyn BufRead) -> bool,
) -> bool {
    match committed_source::lookup(root, relative) {
        CommittedSourceRead::Worktree => std::fs::File::open(root.join(relative))
            .is_ok_and(|file| accepts(&mut std::io::BufReader::new(file))),
        CommittedSourceRead::Committed(bytes) => accepts(&mut bytes.as_slice()),
        CommittedSourceRead::AbsentAtHead => false,
    }
}

fn is_generated_file(root: &Path, relative: &Path, language: LanguageId) -> bool {
    source_satisfies(root, relative, |reader| has_generator_header(reader))
        || (language == LanguageId::Python && is_generated_django_migration(root, relative))
}

fn is_generated_django_migration(root: &Path, relative: &Path) -> bool {
    django_migration::is_migration_path(relative)
        && source_satisfies(root, relative, |reader| {
            django_migration::is_generated_only(reader)
        })
}

fn is_header_checked_language(language: LanguageId) -> bool {
    matches!(
        language,
        LanguageId::TypeScript | LanguageId::JavaScript | LanguageId::Python
    )
}

/// Changed files kept for analysis, and the limitation naming the ones a
/// generator header removed. Only files of an enabled preview language are
/// read; Rust has its own header rule and a disabled language is disclosed
/// by its own advisory.
pub(crate) fn partition_generator_headers(
    root: &Path,
    changed_files: Vec<ChangedFile>,
    enabled: &[LanguageId],
) -> Result<
    (
        Vec<ChangedFile>,
        Option<crate::analysis_outcome::AnalysisLimitation>,
    ),
    String,
> {
    let enabled_language = |language: LanguageId| {
        enabled.contains(&language)
            || (language == LanguageId::JavaScript && enabled.contains(&LanguageId::TypeScript))
    };
    let (generated, kept): (Vec<_>, Vec<_>) = changed_files.into_iter().partition(|file| {
        route(&file.path).is_some_and(|language| {
            is_header_checked_language(language)
                && enabled_language(language)
                && is_generated_file(root, &file.path, language)
        })
    });
    if generated.is_empty() {
        return Ok((kept, None));
    }
    let listed = generated
        .iter()
        .map(|file| file.path.to_string_lossy().replace('\\', "/"))
        .collect::<Vec<_>>();
    let has_django_migration = generated.iter().any(|file| {
        route(&file.path) == Some(LanguageId::Python)
            && is_generated_django_migration(root, &file.path)
    });
    Ok((
        kept,
        Some(generator_header_limitation(&listed, has_django_migration)?),
    ))
}

fn generator_header_limitation(
    files: &[String],
    has_django_migration: bool,
) -> Result<crate::analysis_outcome::AnalysisLimitation, String> {
    use crate::analysis_outcome::{
        AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    let listed = crate::analysis::pipeline::bounded_path_listing(files);
    let markers = if has_django_migration {
        "`@generated`, `generated ... DO NOT EDIT`, or `Generated by Django` on a migration that \
         holds no hand-written code"
    } else {
        "`@generated` or `generated ... DO NOT EDIT`"
    };
    AnalysisLimitation::new(
        AnalysisLimitationKind::LanguageScopeUnsupported,
        AnalysisStage::LanguageAdapter,
        AnalysisRecovery::new(
            AnalysisRecoveryKind::InspectFailure,
            format!(
                "Not analyzed because a comment in the first {HEADER_LINES} lines says a \
                 generator wrote them ({markers}): {listed}. \
                 Test the generator's input or the code that calls it instead. If a file is \
                 hand-written, remove the stale header and run ripr again."
            ),
        )?,
    )
    .with_affected_items(files.len() as u64)?
    .with_detail(format!(
        "{} changed TypeScript, JavaScript or Python file(s) were skipped as generated by their \
         header: {listed}",
        files.len()
    ))
}

#[cfg(test)]
#[path = "generator_header_tests.rs"]
mod tests;
