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
use super::{Module, Names, Run, Value};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{self, Expr, Mod, Stmt};
use std::path::Path;

/// Files longer than this are not run.
const MAX_SOURCE: usize = 400_000;

/// Calls of the owner in a test.
#[derive(Clone, Copy)]
pub(super) struct Spelled<'m> {
    /// The names the test calls it by.
    names: &'m [String],
    /// The names the test gives its module.
    modules: &'m [String],
    owner: &'m str,
}

impl Spelled<'_> {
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
}

/// The changed line and the file it stands in.
#[derive(Clone, Copy)]
pub(in super::super) struct WitnessSite<'s> {
    pub(in super::super) source: &'s str,
    pub(in super::super) line: usize,
    pub(in super::super) old_line_text: &'s str,
}

/// The name a test imports to reach the owner: a method's class.
pub(super) fn imported_name(owner: &PythonOwner) -> &str {
    if owner.class_path.is_empty() {
        &owner.name
    } else {
        &owner.class_path
    }
}

/// Both versions of the module that holds `owner`, when the changed line stands
/// in a plain module-level function, or in a plain method of a plain class.
pub(super) fn with_versions<R>(
    owner: &PythonOwner,
    site: WitnessSite<'_>,
    read: impl FnOnce(&Module<'_>, &Module<'_>) -> Option<R>,
) -> Option<R> {
    let kind = if owner.class_path.is_empty() {
        OwnerKind::Function
    } else {
        OwnerKind::Method
    };
    if owner.owner_kind.as_ref() != Some(&kind)
        || (owner.decorators.iter().any(|name| name != "async_def")
            && !super::methods::is_property(owner))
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
    let mut old = Module::read(&old_source, &old_tree.body);
    let mut new = Module::read(site.source, &new_tree.body);
    old.changed_line = place_of_line(&old_source, site.line)?;
    new.changed_line = place_of_line(site.source, site.line)?;
    // The changed line is the owner's own: a module may hold another
    // function of the name inside a class.
    let function = new.changed(owner)?;
    let first = line_at(site.source, usize::from(function.range.start()))?;
    let last = line_at(site.source, usize::from(function.range.end()))?;
    if !(first..=last).contains(&site.line) || old.changed(owner).is_none() {
        return None;
    }
    read(&old, &new)
}

/// The bytes of one line, without its indentation.
fn place_of_line(source: &str, line: usize) -> Option<std::ops::Range<usize>> {
    let before = source.split_inclusive('\n').take(line.checked_sub(1)?);
    let start = before.map(str::len).sum::<usize>();
    let text = source.get(start..)?.lines().next()?;
    let indented = start + (text.len() - text.trim_start().len());
    Some(indented..start + text.trim_end().len())
}

/// How a test spells the changed function.
pub(super) struct Spellings {
    /// The names it calls it by.
    pub(super) names: Vec<String>,
    /// The names it gives the function's module.
    pub(super) modules: Vec<String>,
}

impl Spellings {
    pub(super) fn subject<'m>(&'m self, owner: &'m PythonOwner) -> Spelled<'m> {
        Spelled {
            names: &self.names,
            modules: &self.modules,
            owner: imported_name(owner),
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
        || rebinding.assigns_attribute(imported_name(owner))
        || !test.generated_inputs.is_empty()
        || !test.decorators.iter().all(|decorator| {
            ["mark.parametrize", "mark.asyncio", "mark.anyio"]
                .iter()
                .any(|mark| decorator.contains(mark))
        })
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
        || test.imports.iter().any(|import| {
            // The test's own `import math` is the module the runs read.
            let same = name == "math" && import.source_module.is_empty() && import.imported == name;
            import.alias == name && !same
        })
}

/// What an import of the owner gives its alias.
#[derive(Clone, Copy, PartialEq)]
enum Binds {
    Function,
    Module,
}

/// `None` for an import that is not known to load the owner's file.
fn binds(import: &PythonImport, owner: &PythonOwner, file: &Path) -> Option<Binds> {
    if import.imported == imported_name(owner)
        && import_source_module_matches_owner(import, owner, file)
    {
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
