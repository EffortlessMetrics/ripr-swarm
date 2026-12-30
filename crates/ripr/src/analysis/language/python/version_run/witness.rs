//! How a test calls the changed function, and both versions of its module.
//!
//! A call counts as the function's only under a name or a module that the test
//! imports from the function's own file, and only where nothing but the test's
//! body and its literal parametrize rows decides what the call is given.

use super::super::module_parse::parse_module_shared;
use super::super::related_tests::{
    import_source_module_matches_owner, module_name_identifies_owner_for, owner_import_modules_for,
};
use super::super::test_activation::has_activation_control;
use super::super::{PythonImport, PythonOwner, PythonTest};
use super::{BTreeSet, Module, Names, Run, Value};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use std::path::Path;

/// Files longer than this are not run.
const MAX_SOURCE: usize = 400_000;

/// Calls of the owner in a test, answered by one version of its module.
#[derive(Clone, Copy)]
pub(super) struct Subject<'m, 'a> {
    /// The names the test calls it by.
    names: &'m [String],
    /// The names the test gives its module.
    modules: &'m [String],
    owner: &'m str,
    module: &'m Module<'a>,
}

impl<'m, 'a> Subject<'m, 'a> {
    pub(super) fn is_called(&self, call: &ast::ExprCall, names: &Names) -> bool {
        match call.func.as_ref() {
            Expr::Name(name) => {
                !names.contains_key(name.id.as_str())
                    && self.names.iter().any(|known| known == name.id.as_str())
            }
            Expr::Attribute(attribute) => {
                attribute.attr.as_str() == self.owner
                    && matches!(attribute.value.as_ref(), Expr::Name(module)
                        if !names.contains_key(module.id.as_str())
                            && self.modules.iter().any(|known| known == module.id.as_str()))
            }
            _ => false,
        }
    }

    /// The result and the module's names the call read.
    pub(super) fn answer(
        &self,
        positional: Vec<Value>,
        keywords: Vec<(String, Value)>,
    ) -> Option<(Value, BTreeSet<String>)> {
        let mut run = Run::new(self.module);
        let value = run.call(self.owner, positional, keywords)?;
        Some((value, run.read))
    }
}

/// The changed line and the file it stands in.
#[derive(Clone, Copy)]
pub(in super::super) struct WitnessSite<'s> {
    pub(in super::super) source: &'s str,
    pub(in super::super) line: usize,
    pub(in super::super) old_line_text: &'s str,
}

/// Both versions of the module that holds `owner`, when the changed line stands
/// in a plain module-level function.
pub(super) fn with_versions<R>(
    owner: &PythonOwner,
    site: WitnessSite<'_>,
    read: impl FnOnce(&Module<'_>, &Module<'_>) -> Option<R>,
) -> Option<R> {
    if !matches!(owner.owner_kind, Some(OwnerKind::Function))
        || !owner.decorators.is_empty()
        || !owner.class_path.is_empty()
        || site.source.len() > MAX_SOURCE
    {
        return None;
    }
    let old_source = with_line(site.source, site.line, site.old_line_text)?;
    let (old_tree, new_tree) = (
        parse_module_shared(&owner.file, &old_source).ok()?,
        parse_module_shared(&owner.file, site.source).ok()?,
    );
    let (Mod::Module(old_tree), Mod::Module(new_tree)) = (old_tree.as_ref(), new_tree.as_ref())
    else {
        return None;
    };
    let old = Module::read(&old_source, &old_tree.body);
    let new = Module::read(site.source, &new_tree.body);
    // The changed line is the owner's own: a module may hold another
    // function of the name inside a class.
    let function = new.functions.get(owner.name.as_str())?;
    let first = line_at(site.source, usize::from(function.range().start()))?;
    let last = line_at(site.source, usize::from(function.range().end()))?;
    if !(first..=last).contains(&site.line) || !old.functions.contains_key(owner.name.as_str()) {
        return None;
    }
    read(&old, &new)
}

/// Both versions of the module that holds the `@property` `owner` of the
/// top-level class `class`, when the changed line stands in its getter
/// (#22970).
pub(super) fn with_class_versions<R>(
    owner: &PythonOwner,
    class: &str,
    site: WitnessSite<'_>,
    read: impl FnOnce(&Module<'_>, &Module<'_>) -> Option<R>,
) -> Option<R> {
    if site.source.len() > MAX_SOURCE {
        return None;
    }
    let old_source = with_line(site.source, site.line, site.old_line_text)?;
    let (old_tree, new_tree) = (
        parse_module_shared(&owner.file, &old_source).ok()?,
        parse_module_shared(&owner.file, site.source).ok()?,
    );
    let (Mod::Module(old_tree), Mod::Module(new_tree)) = (old_tree.as_ref(), new_tree.as_ref())
    else {
        return None;
    };
    let old = Module::read(&old_source, &old_tree.body);
    let new = Module::read(site.source, &new_tree.body);
    let getter = |module: &Module<'_>| {
        module
            .classes
            .get(class)?
            .body
            .iter()
            .find_map(|statement| match statement {
                Stmt::FunctionDef(function) if function.name.as_str() == owner.name => {
                    Some(function.range())
                }
                _ => None,
            })
    };
    let range = getter(&new)?;
    let first = line_at(site.source, usize::from(range.start()))?;
    let last = line_at(site.source, usize::from(range.end()))?;
    // The decorator line is not the getter's body.
    if !(first..=last).contains(&site.line) || getter(&old).is_none() {
        return None;
    }
    read(&old, &new)
}

/// How a test spells the changed function.
pub(super) struct Spellings {
    /// The names it calls it by.
    pub(super) names: Vec<String>,
    /// The names it gives the function's module.
    pub(super) modules: Vec<String>,
}

impl Spellings {
    pub(super) fn subject<'m, 'a>(
        &'m self,
        owner: &'m PythonOwner,
        module: &'m Module<'a>,
    ) -> Subject<'m, 'a> {
        Subject {
            names: &self.names,
            modules: &self.modules,
            owner: &owner.name,
            module,
        }
    }
}

/// How `test` spells the function, unless something other than its body and
/// its literal parametrize rows may decide what a call is given or runs.
pub(super) fn spellings(owner: &PythonOwner, test: &PythonTest) -> Option<Spellings> {
    let rebinding = &test.constant_rebinding;
    if test.doctest_example
        || has_activation_control(test)
        || rebinding.opaque
        || rebinding.fixture_substitution
        || rebinding.assigns_attribute(&owner.name)
        || !test.generated_inputs.is_empty()
        || !test
            .decorators
            .iter()
            .all(|decorator| decorator.contains("mark.parametrize"))
        || !test
            .fixtures
            .iter()
            .all(|fixture| test.direct_parametrized.contains(fixture))
        || test.parametrized != test.parametrize.is_some()
    {
        return None;
    }
    // Another file may answer to the module's name, so an import has to be
    // the owner's own, and so has every other import of the alias.
    let aliases = |wanted: Binds| -> Vec<String> {
        test.imports
            .iter()
            .filter(|import| binds(import, owner, &test.file) == Some(wanted))
            .map(|import| import.alias.clone())
            .filter(|name| {
                !name.contains('.')
                    && !rebinding.module_rebinds(name)
                    && test
                        .imports
                        .iter()
                        .filter(|import| import.alias == *name)
                        .all(|import| binds(import, owner, &test.file) == Some(wanted))
            })
            .collect()
    };
    let names = aliases(Binds::Function);
    let modules = aliases(Binds::Module);
    (!names.is_empty() || !modules.is_empty()).then_some(Spellings { names, modules })
}

/// The literal values of each parametrize row, one empty row without any, and
/// the literals the test's module binds once.
pub(super) fn rows(test: &PythonTest, most: usize) -> Vec<Names> {
    let nothing = Module::read("", &[]);
    let rebinding = &test.constant_rebinding;
    let mut rows: Vec<Names> = match &test.parametrize {
        None => vec![Names::new()],
        Some(cases) => cases
            .cases
            .iter()
            .take(most)
            .map(|case| {
                case.iter()
                    .filter_map(|(name, text)| Some((name.clone(), literal(text, &nothing)?)))
                    .collect()
            })
            .collect(),
    };
    for constant in rebinding.module_constants.iter() {
        if !rebinding.rebinds(&constant.name)
            && !test
                .imports
                .iter()
                .any(|import| import.alias == constant.name)
            && let Some(value) = literal(&constant.value, &nothing)
        {
            for row in &mut rows {
                row.entry(constant.name.clone())
                    .or_insert_with(|| value.clone());
            }
        }
    }
    rows
}

/// Whether something in `test` or its file may give a name the reading used
/// another value.
pub(super) fn may_replace(test: &PythonTest, name: &str) -> bool {
    let rebinding = &test.constant_rebinding;
    rebinding.assigns_attribute(name)
        || rebinding.module_rebinds(name)
        || test.imports.iter().any(|import| import.alias == name)
}

/// What an import of the owner gives its alias.
#[derive(Clone, Copy, PartialEq)]
enum Binds {
    Function,
    Module,
}

/// `None` for an import that is not known to load the owner's file.
fn binds(import: &PythonImport, owner: &PythonOwner, file: &Path) -> Option<Binds> {
    if import.imported == owner.name && import_source_module_matches_owner(import, owner, file) {
        return Some(Binds::Function);
    }
    let module = if import.source_module.is_empty() {
        import.imported.clone()
    } else {
        format!("{}.{}", import.source_module, import.imported)
    };
    ((owner_import_modules_for(owner, file).contains(&module)
        || owner.reexport_modules.contains(&module))
        && module_name_identifies_owner_for(owner, &module, file))
    .then_some(Binds::Module)
}

/// `source` with the text of its 1-based `line` replaced.
fn with_line(source: &str, line: usize, text: &str) -> Option<String> {
    let at = line.checked_sub(1)?;
    let mut lines: Vec<&str> = source.split('\n').collect();
    *lines.get_mut(at)? = text;
    Some(lines.join("\n"))
}

fn line_at(source: &str, offset: usize) -> Option<usize> {
    Some(source.get(..offset)?.matches('\n').count() + 1)
}

/// The value of a literal's text.
fn literal(text: &str, nothing: &Module<'_>) -> Option<Value> {
    let parsed = parse_module_shared(Path::new("value.py"), &format!("({text}\n)")).ok()?;
    let Mod::Module(module) = parsed.as_ref() else {
        return None;
    };
    let [Stmt::Expr(expression)] = module.body.as_slice() else {
        return None;
    };
    Run::new(nothing).value(&expression.value, &Names::new())
}
