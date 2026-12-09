//! Derive file roles from one bounded observation of the selected root. The
//! analyzer consumes syntax and package names only. It never invokes Go.
use super::{
    parser,
    role::{self, FileRoleFact, RoleLimit, SourceInput},
};
use crate::analysis::{
    cancellation,
    go_package::{self, Input, Ownership, selection::SelectionError},
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

const GENERATION: &str = "ripr.go.syntax-role.v1";
use go_package::selection::{
    GO_SYNTAX_MAX_BYTES as MAX_SNAPSHOT_BYTES, GO_SYNTAX_MAX_ENTRIES as MAX_ENTRIES,
};

pub(super) fn roles(root: &Path) -> Result<BTreeMap<PathBuf, FileRoleFact>, SelectionError> {
    let files = read_files(root)?;
    let mut observations = BTreeMap::new();
    let mut inputs = BTreeMap::new();
    for (path, bytes) in &files {
        check_cancelled()?;
        let input = if path.ends_with(".go") {
            let source = if bytes.len() > parser::MAX_BYTES {
                SourceInput::Truncated
            } else {
                std::str::from_utf8(bytes).map_or(SourceInput::Unavailable, SourceInput::Complete)
            };
            let observation = role::observe(Path::new(path), source, || {
                cancellation::checkpoint_typed().is_err()
            });
            let input = match &observation {
                Ok(header) => Input::Source(bytes, Some(header.package_span.clone())),
                Err(_) => Input::File(None),
            };
            observations.insert(path.as_str(), observation);
            input
        } else {
            Input::File(Some(bytes))
        };
        inputs.insert(path.as_str(), input);
    }
    let packages = go_package::resolve(&inputs, GENERATION, MAX_ENTRIES, MAX_SNAPSHOT_BYTES)
        .map_err(SelectionError::Snapshot)?;
    let mut roles = BTreeMap::new();
    for (path, observation) in observations {
        check_cancelled()?;
        let fact = match observation {
            Err(fact) => fact,
            Ok(header) => match packages.sources.get(path) {
                Some(source)
                    if matches!(
                        source.ownership,
                        Ownership::Module(_) | Ownership::Synthetic { .. }
                    ) =>
                {
                    role::package_role(Path::new(path), header.package, source.ordinary_package)
                }
                _ => FileRoleFact::unknown(RoleLimit::PackageUnknown),
            },
        };
        roles.insert(PathBuf::from(path), fact);
    }
    Ok(roles)
}

fn check_cancelled() -> Result<(), SelectionError> {
    cancellation::checkpoint_typed()
        .map_err(|_cancellation| SelectionError::Io(std::io::ErrorKind::Interrupted))
}

#[cfg(unix)]
fn read_files(root: &Path) -> Result<BTreeMap<String, Vec<u8>>, SelectionError> {
    let limits = go_package::selection::Limits {
        entries: MAX_ENTRIES,
        bytes: MAX_SNAPSHOT_BYTES,
        packages: 0,
    };
    crate::analysis::go_package::selection::inventory::read(
        root,
        limits,
        GENERATION.len(),
        check_cancelled,
    )
}

#[cfg(not(unix))]
fn read_files(_: &Path) -> Result<BTreeMap<String, Vec<u8>>, SelectionError> {
    Err(SelectionError::Io(std::io::ErrorKind::Unsupported))
}
