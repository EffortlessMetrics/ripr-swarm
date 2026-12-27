//! Python benchmark files that airspeed velocity declares (#21212).
//!
//! `asv` runs the modules under `benchmark_dir` of an `asv.conf.json` to
//! measure time. They are not shipped and no test asserts on them, so a
//! changed one is evidence code, as a declared Cargo bench is.
//!
//! Only the declaration counts. A `benchmarks` directory without a
//! configuration file, a configuration that does not parse, and a directory
//! that leaves the repository keep their findings.

use crate::analysis::committed_source::read_source_bytes;
use std::path::{Component, Path, PathBuf};

/// The names `asv` looks for.
const CONFIGURATION_FILES: [&str; 2] = ["asv.conf.json", "asv.conf.jsonc"];

/// The directory `asv` uses when the configuration names none.
const DEFAULT_DIRECTORY: &str = "benchmarks";

/// Whether `file` lies in a benchmark directory that an `asv` configuration
/// in one of its parent directories declares.
pub(super) fn is_declared_benchmark(root: &Path, file: &Path) -> bool {
    file.ancestors().skip(1).any(|directory| {
        CONFIGURATION_FILES.iter().any(|name| {
            benchmark_directory(root, &directory.join(name))
                .is_some_and(|declared| file.starts_with(directory.join(declared)))
        })
    })
}

fn benchmark_directory(root: &Path, configuration: &Path) -> Option<PathBuf> {
    let bytes = read_source_bytes(root, configuration).ok()??;
    declared_directory(std::str::from_utf8(&bytes).ok()?)
}

/// The `benchmark_dir` of a configuration, relative to it. `asv` accepts
/// whole-line `//` comments.
fn declared_directory(configuration: &str) -> Option<PathBuf> {
    let json: String = configuration
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .flat_map(|line| [line, "\n"])
        .collect();
    let value: serde_json::Value = serde_json::from_str(&json).ok()?;
    let directory = match value.as_object()?.get("benchmark_dir") {
        None => DEFAULT_DIRECTORY,
        Some(declared) => declared.as_str()?,
    };
    let directory: PathBuf = Path::new(directory)
        .components()
        .filter(|component| !matches!(component, Component::CurDir))
        .collect();
    // The configuration's own directory would cover the whole project.
    let inside = directory
        .components()
        .all(|component| matches!(component, Component::Normal(_)));
    (inside && directory != Path::new("")).then_some(directory)
}

#[cfg(test)]
mod tests;
