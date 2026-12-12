//! A decorator imported from a project module may control collection
//! (#17963). Only follow a direct import and a single stable binding.
//! The workspace cannot prove the runner's import path, so this can only
//! withhold credit. It never establishes that the test cannot run.

use super::super::module_constants::module_stable_names;
use super::super::owners_tests::collect_imports_from_statements;
use super::super::source_facts::parse_module_result;
use super::super::source_utils::SourceText;
use super::{DeclarationSite, PythonActivationControl, PythonImport, PythonTest, mark_aliases};
use rustpython_parser::ast::{Expr, Mod, Stmt};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub(in super::super) fn apply_imported_marks(
    tests: &mut [PythonTest],
    sources: &HashMap<PathBuf, String>,
) {
    // Most files have no candidate decorator. Parse each participating
    // consumer and provider at most once per role, across the entire suite.
    let mut consumers = HashMap::new();
    let mut providers = HashMap::new();
    for test in tests {
        for decorator in &test.decorators {
            if !test.imports.iter().any(|i| {
                i.alias == *decorator
                    && !i.source_module.is_empty()
                    && !matches!(i.source_module.as_str(), "pytest" | "unittest")
            }) {
                continue;
            }
            let imports = consumers
                .entry(test.file.as_path())
                .or_insert_with(|| stable_imports(&test.file, sources));
            let Some(import) = imports.iter().find(|i| i.alias == *decorator) else {
                continue;
            };
            let Some(path) = provider(&test.file, &import.source_module, sources) else {
                continue;
            };
            let controls = providers
                .entry(path)
                .or_insert_with(|| exported_controls(path, &sources[path]));
            let Some(control) = controls.get(&import.imported) else {
                continue;
            };
            let name = match control {
                Export::Mark(name) => name.as_str(),
                Export::Replacement
                    if test.decorators.len() == 1 && test.name == test.qualified_name =>
                {
                    "decorator returning a no-op function"
                }
                Export::Replacement => continue,
            };
            test.activation_controls.push(PythonActivationControl {
                name: format!("imported {name} from {}", import.source_module),
                site: DeclarationSite::Function,
            });
            break;
        }
    }
}

fn stable_imports(path: &Path, sources: &HashMap<PathBuf, String>) -> Vec<PythonImport> {
    let Some(source) = sources.get(path) else {
        return Vec::new();
    };
    let Ok(Mod::Module(module)) = parse_module_result(path, source) else {
        return Vec::new();
    };
    let names = module_stable_names(&SourceText::new(source), &module.body);
    collect_imports_from_statements(path, &module.body)
        .into_iter()
        .filter(|i| !i.source_module.is_empty() && names.holds(&i.alias))
        .collect()
}

fn provider<'a>(
    file: &Path,
    module: &str,
    sources: &'a HashMap<PathBuf, String>,
) -> Option<&'a Path> {
    let stem = PathBuf::from(module.replace('.', "/"));
    let mut candidates = vec![stem.clone(), Path::new("src").join(&stem)];
    if !module.contains('.')
        && let Some(dir) = file
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty() && *dir != Path::new("src"))
    {
        candidates.push(dir.join(&stem));
    }
    let mut found = candidates
        .iter()
        .flat_map(|path| [path.with_extension("py"), path.join("__init__.py")])
        .filter_map(|path| sources.get_key_value(&path).map(|(file, _)| file.as_path()));
    let path = found.next()?;
    (path != file && found.next().is_none()).then_some(path)
}

enum Export {
    Mark(String),
    Replacement,
}

fn exported_controls(path: &Path, source: &str) -> HashMap<String, Export> {
    let mut controls = HashMap::new();
    if !source.contains("skip") && !source.contains("xfail") && !source.contains("return") {
        return controls;
    }
    let Ok(Mod::Module(module)) = parse_module_result(path, source) else {
        return controls;
    };
    let names = module_stable_names(&SourceText::new(source), &module.body);
    for statement in &module.body {
        if let Stmt::FunctionDef(function) = statement
            && super::returns_inert_stub(function)
            && names.holds(function.name.as_str())
        {
            controls.insert(function.name.to_string(), Export::Replacement);
        }
    }
    if !source.contains("skip") && !source.contains("xfail") {
        return controls;
    }
    let imports = collect_imports_from_statements(path, &module.body);
    let runner = |root: &str| {
        names.holds(root)
            && imports.iter().any(|i| {
                i.alias == root
                    && ((i.source_module.is_empty() && i.imported == "pytest")
                        || (i.source_module == "pytest" && i.imported == "mark")
                        || i.source_module == "pytest.mark")
            })
    };
    let marked = mark_aliases(&module.body, &imports);
    if marked.is_empty() {
        return controls;
    }
    let stable = module
        .body
        .iter()
        .filter_map(|stmt| {
            let Stmt::Assign(assign) = stmt else {
                return None;
            };
            let [Expr::Name(target)] = assign.targets.as_slice() else {
                return None;
            };
            let name = super::expr_full_name(&assign.value)?;
            runner(name.split('.').next()?).then_some(target.id.as_str())
        })
        .collect::<std::collections::HashSet<_>>();
    for (name, control) in marked {
        if stable.contains(name.as_str())
            && names.holds(&name)
            && control.starts_with("pytest.mark.")
        {
            controls.insert(name, Export::Mark(control));
        }
    }
    controls
}

#[cfg(test)]
mod tests {
    use super::super::super::owners_tests::extract_tests;
    use super::super::{activation_control, never_runs};
    use super::*;

    const SKIP: &str = "import pytest\nneeds = pytest.mark.skip(reason='off')\n";
    fn read(header: &str, files: &[(&str, &str)]) -> PythonTest {
        let path = Path::new("tests/test_price.py");
        let source = format!("{header}\ndef test_price():\n    assert price(2) == 6\n");
        let mut sources = HashMap::from([(path.to_owned(), source.clone())]);
        sources.extend(files.iter().map(|(p, s)| (PathBuf::from(p), s.to_string())));
        let mut tests = extract_tests(path, &source);
        apply_imported_marks(&mut tests, &sources);
        assert_eq!(tests.len(), 1);
        tests.remove(0)
    }

    #[test]
    fn a_direct_import_of_a_workspace_skip_leaves_collection_conditional() {
        for (path, module) in [
            ("flags.py", "flags"),
            ("tests/conftest.py", "conftest"),
            ("checks/flags.py", "checks.flags"),
            ("src/flags.py", "flags"),
        ] {
            let test = read(
                &format!("from {module} import needs as required\n@required"),
                &[(path, SKIP)],
            );
            assert!(
                activation_control(&test)
                    .is_some_and(|name| name.starts_with("imported pytest.mark.skip from ")),
                "{path}"
            );
            assert_eq!(never_runs(&test), None);
        }
    }

    #[test]
    fn ambiguous_imports_rebinding_and_inactive_marks_keep_credit() {
        let header = "from flags import needs\n@needs";
        for provider in [
            "import pytest\nneeds = pytest.mark.skipif(False, reason='no')\n",
            "import pytest\npytest = other\nneeds = pytest.mark.skip\n",
            "import pytest\nneeds = pytest.mark.slow\n",
            "import pytest\nneeds = pytest.mark.skip\nneeds = pytest.mark.slow\n",
        ] {
            assert_eq!(
                activation_control(&read(header, &[("flags.py", provider)])),
                None
            );
        }
        assert_eq!(
            activation_control(&read(
                header,
                &[("flags.py", SKIP), ("tests/flags.py", SKIP)]
            )),
            None
        );
        assert_eq!(
            activation_control(&read(
                "from flags import needs\nneeds = lambda fn: fn\n@needs",
                &[("flags.py", SKIP)]
            )),
            None
        );
    }

    #[test]
    fn imported_noop_and_forwarding_decorators_have_different_activation() {
        let stub =
            "def disabled(fn):\n    def replacement():\n        pass\n    return replacement\n";
        let header = "from helpers import disabled as off\n@off";
        let test = read(header, &[("helpers.py", stub)]);
        assert_eq!(
            activation_control(&test),
            Some("imported decorator returning a no-op function from helpers")
        );
        assert_eq!(never_runs(&test), None);
        let live = stub.replace("pass", "return fn()");
        assert_eq!(
            activation_control(&read(header, &[("helpers.py", &live)])),
            None
        );
        let stacked = format!("{header}\n@other");
        assert_eq!(
            activation_control(&read(&stacked, &[("helpers.py", stub)])),
            None
        );
    }
}
