//! A second reading of a changed package from its own files alone (#21625).
//!
//! The main pass also indexes the packages that depend on the changed one. A
//! type of theirs that shares its name with the changed method's type leaves
//! that name with two meanings, so the changed package's own tests are no
//! longer known to call the changed method. Nothing in the changed package names
//! that type when no dependency of it, dev-dependencies included, leads to the
//! type's package, or when none of its files takes the name from a dependency
//! (#23404). What its own tests show is then what a run over that package alone
//! reads.

use super::super::LanguageDiffResult;
use crate::analysis::classify;
use crate::analysis::facts::{FunctionImplContext, FunctionSummary, RustIndex};
use crate::analysis::workspace;
use crate::domain::{ExposureClass, Finding};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Whether `path` is in `package`; every path is when there is no package.
pub(super) fn holds(package: Option<&str>, path: &Path) -> bool {
    package.is_none_or(|package| workspace::package_root(path).as_deref() == Some(package))
}

/// The changed packages with a finding short of `exposed` in a method whose
/// type shares its name with a type of another indexed package. A package with
/// a changed file for which `composed_elsewhere` holds has no reading of its
/// own, nor has one whose code `may_name` that other type: its tests may mean
/// either.
pub(super) fn shadowed_packages(
    index: &RustIndex,
    findings: &[Finding],
    changed: &[PathBuf],
    composed_elsewhere: impl Fn(&Path) -> bool,
    may_name: impl Fn(&FunctionSummary, &str, &Path) -> bool,
) -> BTreeSet<String> {
    let mut asked = BTreeSet::new();
    let mut types = BTreeSet::new();
    let mut shadowed = BTreeSet::new();
    for finding in findings {
        if finding.class == ExposureClass::Exposed {
            continue;
        }
        let Some(owner) = finding.probe.owner.as_ref() else {
            continue;
        };
        if !asked.insert(owner.clone()) {
            continue;
        }
        let Some(function) = index
            .functions()
            .iter()
            .find(|function| function.id == *owner)
        else {
            continue;
        };
        let Some(package) = workspace::package_root(&function.file) else {
            continue;
        };
        if shadowed.contains(&package)
            || changed.iter().any(|path| {
                composed_elsewhere(path)
                    && workspace::package_root(path).as_deref() == Some(package.as_str())
            })
        {
            continue;
        }
        // Every method of one type gets the same answer.
        if let FunctionImplContext::Impl { self_type } = &function.impl_context
            && !types.insert((package.clone(), self_type.clone()))
        {
            continue;
        }
        let rivals = classify::owner_type_declared_outside(index, function, |file| {
            holds(Some(&package), file)
        });
        if !rivals.is_empty()
            && !rivals
                .iter()
                .any(|rival| may_name(function, &package, rival))
        {
            shadowed.insert(package);
        }
    }
    shadowed
}

/// Replaces each finding short of `exposed` by the one `alone` has for the same
/// probe, when that one is `exposed`.
pub(super) fn adopt_exposed(result: &mut LanguageDiffResult, alone: LanguageDiffResult) {
    let mut adopted = false;
    let mut alone_findings = alone.findings;
    for finding in &mut result.findings {
        if finding.class == ExposureClass::Exposed {
            continue;
        }
        let mut same = alone_findings
            .iter()
            .enumerate()
            .filter(|(_, other)| other.probe == finding.probe)
            .map(|(at, _)| at);
        let (Some(at), None) = (same.next(), same.next()) else {
            continue;
        };
        if alone_findings[at].class == ExposureClass::Exposed {
            *finding = alone_findings.swap_remove(at);
            adopted = true;
        }
    }
    if adopted {
        result.value_origins.extend(alone.value_origins);
    }
}
