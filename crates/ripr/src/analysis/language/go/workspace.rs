//! Derive file roles from one bounded observation of the selected root. The
//! analyzer consumes syntax and package names only. It never invokes Go.
use super::{
    GoAdapter,
    declarations::{self, FileResult},
    imports::{ProjectFile, Target},
    parser,
    role::{self, FileRoleFact, GoFileRole, RoleLimit, SourceInput},
};
use crate::analysis::{
    cancellation,
    go_package::{self, Input, Ownership, selection::SelectionError},
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

const GENERATION: &str = "ripr.go.syntax-role.registration.v1";
const MAX_ENTRIES: usize = 50_000;
const MAX_SNAPSHOT_BYTES: usize = 16 * 1024 * 1024;

pub(super) struct FileFacts {
    pub(super) role: FileRoleFact,
    pub(super) declarations: Option<Result<FileResult, parser::Limit>>,
}

impl FileFacts {
    pub(super) fn registered_count(&self) -> usize {
        match &self.declarations {
            Some(Ok(FileResult::Discovered(facts))) => facts.rows.len(),
            _ => 0,
        }
    }
}

pub(super) fn inspect(root: &Path) -> Result<BTreeMap<PathBuf, FileFacts>, SelectionError> {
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
            let observation = role::observe_input(
                Path::new(path),
                source,
                || cancellation::checkpoint_typed().is_err(),
                true,
            );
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
    // A conflicting or unreadable module boundary cannot establish that an
    // import of "testing" denotes the standard library.
    let standard_testing = packages.modules.values().all(|m| {
        m.as_ref()
            .is_ok_and(|m| m.path != "testing" && m.unresolved_replacements.is_empty())
    });
    let mut roles = BTreeMap::new();
    for (path, observation) in observations {
        check_cancelled()?;
        let damaged = observation.as_ref().is_ok_and(|h| h.bad_syntax);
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
        let mut declarations = None;
        if matches!(
            fact.role,
            GoFileRole::SamePackageTest | GoFileRole::ExternalTest
        ) && let Some(source_file) = packages.sources.get(path)
            && let Ownership::Module(package) = &source_file.ownership
            && let Some(source) = files.get(path).and_then(|b| std::str::from_utf8(b).ok())
        {
            let project = ProjectFile {
                file: path,
                captured_source: source,
                package,
                revision: &packages.currentness,
            };
            let cancelled = || cancellation::checkpoint_typed().is_err();
            // Reparse each selected test file once after its package is known.
            // Imports, lexical ownership and declaration spans share that tree.
            declarations = Some(parser::bounded_tree(source, cancelled).and_then(|tree| {
                let root = tree.root_node();
                let imports = GoAdapter::imports_from_tree(
                    path,
                    Some(project),
                    source,
                    root,
                    |written| {
                        if written == "testing" && standard_testing {
                            Target::External
                        } else {
                            Target::Unresolved
                        }
                    },
                    cancelled,
                )?;
                declarations::discover(
                    declarations::FileSyntax {
                        path,
                        source,
                        root,
                        role: fact.role,
                    },
                    &packages,
                    &imports,
                    cancelled,
                )
            }));
            check_cancelled()?;
        }
        let role = if damaged {
            FileRoleFact::unknown(RoleLimit::InvalidSyntax)
        } else {
            fact
        };
        roles.insert(PathBuf::from(path), FileFacts { role, declarations });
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

#[cfg(all(test, unix))]
mod tests {
    use super::{
        declarations::{FileResult, subtests::Tree},
        inspect,
    };
    #[test]
    fn workspace_returns_bound_subtests_with_file_currentness()
    -> Result<(), Box<dyn std::error::Error>> {
        let project = tempfile::tempdir()?;
        std::fs::write(
            project.path().join("go.mod"),
            "module example.org/workspace\n",
        )?;
        std::fs::write(project.path().join("policy.go"), "package p\n")?;
        let file = project.path().join("policy_test.go");
        let source = "package p\nimport \"testing\"\nfunc TestRoute(t *testing.T){t.Run(\"x\",func(*testing.T){})}\n";
        std::fs::write(&file, source)?;
        let read = || -> Result<(String, String), Box<dyn std::error::Error>> {
            let files = inspect(project.path()).map_err(|e| format!("{e:?}"))?;
            let Some(Ok(FileResult::Discovered(result))) =
                &files[std::path::Path::new("policy_test.go")].declarations
            else {
                return Err("missing file facts".into());
            };
            let Some(Tree::Registered(rows)) =
                result.subtests.get(&result.rows[0].declaration.start)
            else {
                return Err("missing current subtests".into());
            };
            assert_eq!(rows.len(), 1);
            Ok((
                result.source_digest.clone(),
                rows[0]
                    .component
                    .as_ref()
                    .map_err(|e| format!("{e:?}"))?
                    .clone(),
            ))
        };
        let before = read()?;
        assert_eq!(before.1, "x");
        std::fs::write(&file, source.replace("\"x\"", "\"new name\""))?;
        let after = read()?;
        assert_eq!(after.1, "new_name");
        assert_ne!(before.0, after.0);
        Ok(())
    }
}
