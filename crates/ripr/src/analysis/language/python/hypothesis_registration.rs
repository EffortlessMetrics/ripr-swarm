//! A module can register a generated unittest TestCase without declaring a test
//! function. Preserve where that happens without synthesizing a test or oracle.

mod dependencies;
pub(super) use dependencies::expand;

use super::module_constants::PythonModuleNames;
use super::owners_tests::collect_imports_from_statements;
use super::source_utils::{SourceText, line_for_range_start};
use rustpython_parser::ast::{Expr, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Registration {
    pub(super) name: String,
    pub(super) line: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct GeneratedTests {
    pub(super) file: PathBuf,
    pub(super) registrations: Vec<Registration>,
    modules: BTreeMap<String, dependencies::ModuleReference>,
    unresolved_import: bool,
}

impl GeneratedTests {
    pub(super) fn read(
        file: &Path,
        source: &SourceText<'_>,
        statements: &[Stmt],
        stable: &PythonModuleNames<'_>,
        writes: &[String],
        module_writes: &[super::module_constants::PythonModuleAttributeWrite],
    ) -> Option<Self> {
        if !super::source_utils::is_test_file(file)
            || !source.contains("TestCase")
            || !source.contains("hypothesis")
            || writes
                .iter()
                .any(|name| matches!(name.as_str(), "RuleBasedStateMachine" | "TestCase"))
        {
            return None;
        }
        // A stable package binding can still point at a replaced stateful module.
        let stable_stateful = !module_writes
            .iter()
            .any(|write| write.module == "hypothesis" && write.attribute == "stateful");
        let mut bases = BTreeSet::new();
        let mut machines = BTreeSet::new();
        let mut registrations = Vec::new();
        for stmt in statements {
            match stmt {
                Stmt::Import(_) | Stmt::ImportFrom(_) => {
                    for imp in collect_imports_from_statements(file, std::slice::from_ref(stmt)) {
                        let absolute = if imp.source_module.is_empty() {
                            imp.imported
                        } else {
                            format!("{}.{}", imp.source_module, imp.imported)
                        };
                        let base_tail = match absolute.as_str() {
                            "hypothesis" if stable_stateful => ".stateful.RuleBasedStateMachine",
                            "hypothesis.stateful" if stable_stateful => ".RuleBasedStateMachine",
                            "hypothesis.stateful.RuleBasedStateMachine" => "",
                            _ => continue,
                        };
                        if stable.holds(imp.alias.split('.').next()?) {
                            bases.insert(format!("{}{base_tail}", imp.alias));
                        }
                    }
                }
                Stmt::ClassDef(class)
                    if class.decorator_list.is_empty()
                        && class.keywords.is_empty()
                        && stable.holds(class.name.as_str()) =>
                {
                    let [base] = class.bases.as_slice() else {
                        continue;
                    };
                    if dotted_name(base).is_some_and(|name| bases.contains(&name))
                        && super::module_constants::class_scope_names(&class.body)
                            .is_some_and(|names| !names.iter().any(|name| name == "TestCase"))
                    {
                        machines.insert(class.name.as_str());
                    }
                }
                Stmt::Assign(assign) => {
                    let ([Expr::Name(target)], Expr::Attribute(value)) =
                        (assign.targets.as_slice(), &*assign.value)
                    else {
                        continue;
                    };
                    if target.id.starts_with("Test")
                        && stable.holds(target.id.as_str())
                        && value.attr.as_str() == "TestCase"
                        && matches!(&*value.value, Expr::Name(local) if machines.contains(local.id.as_str()))
                    {
                        registrations.push(Registration {
                            name: target.id.to_string(),
                            line: line_for_range_start(source, stmt.range()),
                        });
                    }
                }
                _ => {}
            }
        }
        if registrations.is_empty() {
            return None;
        }
        let (modules, unresolved_import) = dependencies::dependencies(file, statements);
        Some(Self {
            file: file.to_owned(),
            registrations,
            modules,
            unresolved_import,
        })
    }

    pub(super) fn framework_available(&self, root: &Path) -> bool {
        // Source bindings cannot distinguish an installed Hypothesis from a
        // workspace package of the same name on the normal import route.
        [
            Path::new(""),
            Path::new("src"),
            self.file.parent().unwrap_or(Path::new("")),
        ]
        .iter()
        .all(|dir| {
            let dir = root.join(dir);
            !dir.join("hypothesis.py").is_file() && !dir.join("hypothesis/__init__.py").is_file()
        })
    }

    pub(super) fn extend_limitations(
        &self,
        limits: &mut Vec<super::AnalysisLimitation>,
    ) -> Result<(), String> {
        for registration in &self.registrations {
            let detail: String = self
                .detail(registration)
                .chars()
                .take(crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS)
                .collect();
            let limit=super::AnalysisLimitation::new(super::AnalysisLimitationKind::LanguageScopeUnsupported,super::AnalysisStage::LanguageAdapter,
                super::AnalysisRecovery::new(super::AnalysisRecoveryKind::Retry,"Inspect the state machine and run the project's configured Python tests to check generated behavior.")?)
                .with_affected_items(1)?.with_detail(detail)?;
            limits.push(
                limit
                    .clone()
                    .with_path(super::normalized_path(&self.file))
                    .unwrap_or(limit),
            );
        }
        Ok(())
    }

    pub(super) fn relevant(&self, file: &Path) -> bool {
        self.file == file || self.unresolved_import || self.imports(file)
    }

    fn imports(&self, file: &Path) -> bool {
        super::related_tests::owner_module_paths(file)
            .iter()
            .any(|module| self.modules.contains_key(module))
    }

    pub(super) fn detail(&self, registration: &Registration) -> String {
        format!(
            "unsupported_generated_registration: Hypothesis state-machine TestCase `{}` is declared at {}:{}. Static analysis does not inspect its generated rule sequences or assertions.",
            registration.name,
            super::normalized_path(&self.file),
            registration.line
        )
    }
}

fn dotted_name(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name(node) => Some(node.id.to_string()),
        Expr::Attribute(attribute) => Some(format!(
            "{}.{}",
            dotted_name(&attribute.value)?,
            attribute.attr
        )),
        _ => None,
    }
}

pub(super) fn disclose(findings: &mut [crate::domain::Finding], registrations: &[GeneratedTests]) {
    for finding in findings {
        for group in registrations
            .iter()
            .filter(|group| group.relevant(&finding.probe.location.file))
        {
            for registration in &group.registrations {
                finding.evidence.push(group.detail(registration));
            }
            if group.unresolved_import && !group.imports(&finding.probe.location.file) {
                finding.evidence.push("The registration's import dependencies could not be completely resolved; their relevance to this change is unknown.".to_owned());
            }
            if finding.class == crate::domain::ExposureClass::NoStaticPath {
                finding
                    .static_limit_kind
                    .get_or_insert(crate::domain::StaticLimitKind::UnsupportedSyntax);
                finding.ripr.reach.state = crate::domain::StageState::Unknown;
                finding.ripr.reveal.observe.state = crate::domain::StageState::Unknown;
                finding.ripr.reveal.discriminate.state = crate::domain::StageState::Unknown;
                finding.ripr.reach.summary = "Static analysis found no indexed ordinary-test path. Reach from the registered Hypothesis state machine is unresolved.".to_owned();
                finding.ripr.reveal.observe.summary = "No indexed assertion observes this change. The generated state machine's assertions were not analyzed.".to_owned();
                finding.ripr.reveal.discriminate.summary =
                    "Discrimination by generated Hypothesis tests is unresolved.".to_owned();
                finding
                    .confidence_basis
                    .retain(|cap| *cap != crate::domain::ConfidenceCap::NoRelatedTest);
                finding.missing = vec!["Static analysis has no indexed path from an ordinary Python test to this change. Inspect the registered Hypothesis state machine and run the project's configured tests to check its generated behavior.".to_owned()];
            }
        }
    }
}

#[cfg(test)]
mod tests;
