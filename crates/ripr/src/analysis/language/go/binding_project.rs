//! Package-level lookup for selector binding. All observations belong to the
//! same snapshot that supplied the syntax and the build-selected package IDs.
use super::{
    build_context::BuildLimit,
    imports::{FileImports, Target},
    role::{FileRoleFact, GoFileRole, RoleLimit},
    scope::{Enclosing, Kind, ScopeFacts},
};
use crate::analysis::go_package::{self, Ownership, PackageFacts, PackageId};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

struct Declaration<'s> {
    path: &'s str,
    span: Range<usize>,
}

#[derive(Default)]
struct Names<'s> {
    // A present key containing None has multiple declarations in its scope.
    production: BTreeMap<String, Option<Declaration<'s>>>,
    tests: BTreeMap<String, Option<Declaration<'s>>>,
}

pub(super) struct BindingProject<'p, 's> {
    packages: &'p PackageFacts<'s>,
    /// Only a standalone module whose dependency graph has no other possible
    /// package provider can use the local import-path map.
    local_imports: bool,
    targets: BTreeMap<String, PackageId<'s>>,
    names: BTreeMap<PackageId<'s>, Names<'s>>,
    kinds: BTreeMap<&'s str, BTreeMap<usize, (usize, Kind)>>,
    incomplete: BTreeSet<String>,
    incomplete_tests: BTreeSet<String>,
}

impl<'p, 's> BindingProject<'p, 's> {
    pub(super) fn new(packages: &'p PackageFacts<'s>, files: &BTreeMap<String, Vec<u8>>) -> Self {
        let local_imports = packages.modules.len() == 1
            && files
                .get("go.mod")
                .is_some_and(|bytes| go_package::dependency_free(bytes))
            && !files.keys().any(|path| {
                path.rsplit('/').next() == Some("go.work")
                    || path.split('/').any(|part| part == "vendor")
            });
        Self {
            packages,
            local_imports,
            targets: BTreeMap::new(),
            names: BTreeMap::new(),
            kinds: BTreeMap::new(),
            incomplete: BTreeSet::new(),
            incomplete_tests: BTreeSet::new(),
        }
    }

    pub(super) fn observe(
        &mut self,
        path: &str,
        fact: &FileRoleFact,
        scope: Option<&ScopeFacts<'_>>,
    ) {
        // These roles cannot contribute names to the chosen build. Generated,
        // unreadable and unmodeled files can, so they must withhold lookup.
        if matches!(
            fact.role,
            GoFileRole::Vendor | GoFileRole::Ignored | GoFileRole::Testdata
        ) || matches!(
            fact.limitation,
            Some(RoleLimit::Build(BuildLimit::Excluded))
        ) {
            return;
        }
        let test = path.ends_with("_test.go");
        let parsed = self
            .packages
            .sources
            .get_key_value(path)
            .and_then(|(&key, file)| {
                let Ownership::Module(package) = &file.ownership else {
                    return None;
                };
                let declarations = scope?.package_declarations().ok()?;
                Some((key, package, declarations))
            });
        let Some((path, package, declarations)) = parsed.filter(|_| {
            fact.limitation.is_none()
                && matches!(
                    fact.role,
                    GoFileRole::Production | GoFileRole::SamePackageTest | GoFileRole::ExternalTest
                )
        }) else {
            let limited = if test {
                &mut self.incomplete_tests
            } else {
                &mut self.incomplete
            };
            limited.insert(directory(path).to_owned());
            return;
        };
        if self.local_imports && fact.role == GoFileRole::Production {
            let target = package.directory.map_or_else(
                || package.module.to_owned(),
                |dir| format!("{}/{dir}", package.module),
            );
            self.targets
                .entry(target)
                .or_insert_with(|| package.clone());
        }
        let names = self.names.entry(package.clone()).or_default();
        let names = if test {
            &mut names.tests
        } else {
            &mut names.production
        };
        let kinds = self.kinds.entry(path).or_default();
        for (name, binding) in declarations {
            let span = &binding.declaration;
            kinds.insert(span.start, (span.end, binding.kind));
            names
                .entry(name.to_owned())
                .and_modify(|existing| *existing = None)
                .or_insert_with(|| {
                    Some(Declaration {
                        path,
                        span: span.clone(),
                    })
                });
        }
    }

    /// For signature lookup we only need to exclude the predeclared
    /// names. Recognize these standard package names in a closed module
    /// without turning that into selector or call-target evidence.
    pub(super) fn signature_target(
        &self,
        importer: &PackageId<'s>,
        written: &str,
    ) -> Target<'_, PackageId<'s>> {
        if self.local_imports
            && matches!(written, "errors" | "fmt")
            && !self.targets.contains_key(written)
        {
            Target::External
        } else {
            self.import_target(importer, written)
        }
    }

    pub(super) fn import_target(
        &self,
        importer: &PackageId<'s>,
        written: &str,
    ) -> Target<'_, PackageId<'s>> {
        let Some(target) = self.targets.get(written) else {
            return Target::Unresolved;
        };
        // Keep reserved standard paths and restricted internal packages out of
        // this proof. A reachable directory alone is not admission to import it.
        let nonstandard = written
            .split('/')
            .next()
            .is_some_and(|prefix| prefix.contains('.'));
        let dir = target.directory.unwrap_or("");
        if !nonstandard
            || target.name == "main"
            || target == importer
            || target.module != importer.module
            || dir.split('/').any(|c| c == "internal")
            || self.incomplete.contains(dir)
        {
            return Target::Unresolved;
        }
        Target::Repository {
            id: target,
            declared_name: target.name,
        }
    }

    pub(super) fn enclosing<'i>(
        &'i self,
        path: &str,
        package: &PackageId<'s>,
        imports: &'i FileImports<'_, PackageId<'s>>,
        name: &str,
    ) -> Enclosing<'i> {
        let current = imports.identity.project.as_ref().is_some_and(|p| {
            p.file == path && p.package == package && p.revision == self.packages.currentness
        });
        let dir = directory(path);
        let test = path.ends_with("_test.go");
        if !current
            || self.incomplete.contains(dir)
            || (test && self.incomplete_tests.contains(dir))
        {
            return Enclosing::Limited;
        }
        let names = self.names.get(package);
        let production = names.and_then(|n| n.production.get(name));
        let tests = names.and_then(|n| n.tests.get(name)).filter(|_| test);
        let symbol = match (production, tests) {
            (None, None) => None,
            (Some(Some(d)), None) | (None, Some(Some(d))) => Some(d),
            _ => return Enclosing::Limited,
        };
        if let Some(row) = imports.registered(name) {
            return match (&row.path, symbol) {
                (Some(import_path), None) => Enclosing::Import {
                    path: import_path,
                    declaration: row.span.clone(),
                },
                _ => Enclosing::Limited,
            };
        }
        if !imports.excludes_name(name) {
            return Enclosing::Limited;
        }
        match symbol {
            Some(declaration) if declaration.path != path => Enclosing::OtherFile {
                path: declaration.path,
                declaration: declaration.span.clone(),
            },
            // Same-file declarations are already owned by ScopeFacts::owner_at.
            _ => Enclosing::Absent,
        }
    }

    pub(super) fn other_kind(&self, file: &str, span: &Range<usize>) -> Option<Kind> {
        self.kinds
            .get(file)?
            .get(&span.start)
            .and_then(|&(end, kind)| (end == span.end).then_some(kind))
    }
}

fn directory(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

#[cfg(test)]
#[path = "binding_project_tests.rs"]
mod tests;
