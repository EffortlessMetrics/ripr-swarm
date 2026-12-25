//! Finds an assertion that passes on one version of a function and fails on
//! the other (#21049).
//!
//! The test's own statements run twice, once with calls of the function
//! answered by its old text and once by its new text. An `==`, `is` or
//! `assertEqual` counts when one side has the same value both times and the
//! other side equals it exactly once: what the test states is one version's
//! result, so a wrong reading of the function would have to agree with what
//! the test's author wrote down. Reading stops at the first statement that
//! could leave the test, so every assertion it finds runs with its test.

use super::super::module_parse::parse_module_shared;
use super::super::owner_result_field::dedent;
use super::super::owners_tests::import_source_module;
use super::super::related_tests::{
    PythonRelatedCandidate, PythonRelationKind, import_source_module_matches_owner,
    module_name_identifies_owner_for, owner_import_modules_for,
};
use super::super::test_activation::has_activation_control;
use super::super::{PythonFramework, PythonImport, PythonOwner, PythonTest};
use super::{BTreeSet, Module, Names, Run, Value, bind, builtins};
use crate::analysis::stable_path_text;
use crate::domain::OwnerKind;
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use std::path::Path;

/// Files longer than this are not run.
const MAX_SOURCE: usize = 400_000;
/// Parametrized rows and assertions read per finding.
const MAX_ROWS: usize = 64;
const MAX_ASSERTIONS: usize = 200;
/// The longest value a message shows.
const SHOWN: usize = 60;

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

    /// The result, the module's names the call read, and the ones of these
    /// that hold a list or dict.
    pub(super) fn answer(
        &self,
        positional: Vec<Value>,
        keywords: Vec<(String, Value)>,
    ) -> Option<(Value, BTreeSet<String>, BTreeSet<String>)> {
        let mut run = Run::new(self.module, None);
        let value = run.call(self.owner, positional, keywords)?;
        Some((value, run.read, run.changeable))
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
        || owner.decorators.iter().any(|name| name != "async_def")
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

/// The sentence that names an assertion only one version passes.
pub(in super::super) fn separating_assertion(
    owner: &PythonOwner,
    site: WitnessSite<'_>,
    candidates: &[PythonRelatedCandidate<'_>],
) -> Option<String> {
    // A test's object or a coroutine is not a value this reading follows.
    if !owner.class_path.is_empty() || !owner.decorators.is_empty() {
        return None;
    }
    with_versions(owner, site, |old, new| {
        candidates
            .iter()
            .filter(|candidate| {
                candidate.forwarder.is_none()
                    && matches!(
                        candidate.relation,
                        PythonRelationKind::SyntacticCall | PythonRelationKind::ImportAliasCall
                    )
            })
            .find_map(|candidate| in_test(owner, candidate.test, old, new))
    })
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
            owner: imported_name(owner),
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
        || test.imports.iter().any(|import| import.alias == name)
}

fn in_test(
    owner: &PythonOwner,
    test: &PythonTest,
    old: &Module<'_>,
    new: &Module<'_>,
) -> Option<String> {
    let spelled = spellings(owner, test)?;
    let body_text = dedent(&test.body_text);
    let parsed = parse_module_shared(&test.file, &body_text).ok()?;
    let Mod::Module(module) = parsed.as_ref() else {
        return None;
    };
    let [Stmt::FunctionDef(function)] = module.body.as_slice() else {
        return None;
    };
    let nothing = Module::read("", &[]);
    rows(test, MAX_ROWS).into_iter().find_map(|row| {
        let watch = |module| {
            let mut watcher = Watcher {
                run: Run::new(&nothing, Some(spelled.subject(owner, module))),
                unittest: test.framework == PythonFramework::Unittest,
                body_text: &body_text,
                owner,
                file: &test.file,
                unread: BTreeSet::new(),
                seen: Vec::new(),
            };
            watcher.block(&function.body, &mut row.clone());
            watcher
        };
        let (before, after) = (watch(old), watch(new));
        // Something may give a name the reading used another value.
        if before
            .run
            .read
            .union(&after.run.read)
            .any(|name| may_replace(test, name))
        {
            return None;
        }
        // A list or dict can also be changed in place, by code of the test's
        // file or of a `conftest.py`.
        if before
            .run
            .changeable
            .union(&after.run.changeable)
            .any(|name| {
                test.constant_rebinding.setup_may_change(name) || test.body_text.contains(name)
            })
        {
            return None;
        }
        // A test that fails whichever version runs tells nothing apart.
        let fails = |watcher: &Watcher<'_, '_, '_>| {
            watcher
                .seen
                .iter()
                .flatten()
                .any(|seen| passes(seen) == Some(false))
        };
        if fails(&before) && fails(&after) {
            return None;
        }
        before
            .seen
            .iter()
            .zip(&after.seen)
            .find_map(|(before, after)| {
                let (line, old, new) = separated(before.as_ref()?, after.as_ref()?)?;
                let line = test.line.checked_add(line)?.checked_sub(1)?;
                // The extractor has to know the assertion too.
                test.assertions
                    .iter()
                    .any(|known| known.line == line)
                    .then(|| {
                        let place = format!(
                            "The exact assertion at {}:{line} tells the two versions of `{}` apart",
                            stable_path_text(&test.file),
                            owner.name
                        );
                        match old.zip(new) {
                            Some((old, new)) => format!(
                                "{place}: `{old}` with the old line and `{new}` with the new one."
                            ),
                            None => format!("{place}."),
                        }
                    })
            })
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
    Run::new(nothing, None).value(&expression.value, &Names::new())
}

/// How an assertion compares.
#[derive(Clone, Copy, PartialEq)]
enum Check {
    Equal,
    Identical,
}

/// A check with its left and right side.
type Sides = (Check, Value, Value);

/// The two sides of one assertion that ran.
struct Seen {
    /// Counted from the test's first line.
    line: usize,
    check: Check,
    left: Value,
    right: Value,
}

struct Watcher<'m, 'a, 't> {
    run: Run<'m, 'a>,
    unittest: bool,
    body_text: &'t str,
    owner: &'t PythonOwner,
    /// The test's file.
    file: &'t Path,
    /// Names the test bound to something that is not read.
    unread: BTreeSet<String>,
    /// One entry per assertion that ran; `None` for one that is not read.
    seen: Vec<Option<Seen>>,
}

impl Watcher<'_, '_, '_> {
    /// The value of `expression`, unless it reads a name the test gave
    /// something that is not read.
    fn value(&mut self, expression: &Expr, names: &Names) -> Option<Value> {
        let mut known = true;
        super::walk_expr(expression, &mut |part| {
            if let Expr::Name(name) = part {
                known &=
                    names.contains_key(name.id.as_str()) || !self.unread.contains(name.id.as_str());
            }
        });
        if known {
            self.run.value(expression, names)
        } else {
            None
        }
    }

    /// An import in the test, which has to load the owner for calls through
    /// it to be read.
    fn imported(&mut self, alias: &ast::Alias, source_module: String) {
        let bound = alias.asname.as_ref().unwrap_or(&alias.name).to_string();
        let import = PythonImport {
            imported: alias.name.to_string(),
            alias: bound.clone(),
            source_module,
        };
        if binds(&import, self.owner, self.file).is_none() {
            self.unread.insert(bound);
        }
    }

    /// Drops the names `target` binds.
    fn forget(&mut self, target: &Expr, names: &mut Names) -> Option<()> {
        match target {
            Expr::Name(name) => {
                names.remove(name.id.as_str());
                self.unread.insert(name.id.to_string());
                Some(())
            }
            Expr::Tuple(tuple) => tuple
                .elts
                .iter()
                .try_for_each(|target| self.forget(target, names)),
            _ => None,
        }
    }

    /// `None` at the first statement that may leave the test.
    fn block(&mut self, body: &[Stmt], names: &mut Names) -> Option<()> {
        for statement in body {
            if self.seen.len() >= MAX_ASSERTIONS {
                return None;
            }
            match statement {
                Stmt::Assert(assertion) => {
                    let sides = self.condition(&assertion.test, names);
                    self.saw(statement, sides);
                }
                Stmt::Expr(expression) => match expression.value.as_ref() {
                    Expr::Constant(_) => {}
                    Expr::Call(call) => {
                        let sides = self.unittest_call(call, names)?;
                        self.saw(statement, sides);
                    }
                    _ => return None,
                },
                Stmt::Assign(assign) => {
                    let value = self.value(&assign.value, names);
                    if value.is_none() && !self.stays(&assign.value, names) {
                        return None;
                    }
                    for target in &assign.targets {
                        let bound = value
                            .clone()
                            .is_some_and(|value| bind(target, value, names).is_some());
                        if !bound {
                            self.forget(target, names)?;
                        }
                    }
                }
                Stmt::For(each) if each.orelse.is_empty() => {
                    let (Value::List(items) | Value::Tuple(items)) =
                        self.value(&each.iter, names)?
                    else {
                        return None;
                    };
                    for item in items.into_iter().take(MAX_ROWS) {
                        bind(&each.target, item, names)?;
                        self.block(&each.body, names)?;
                    }
                }
                Stmt::Import(import) => {
                    for alias in &import.names {
                        self.imported(alias, String::new());
                    }
                }
                Stmt::ImportFrom(import) => {
                    let module = import_source_module(self.file, import);
                    for alias in &import.names {
                        self.imported(alias, module.clone());
                    }
                }
                Stmt::Pass(_) => {}
                _ => return None,
            }
        }
        Some(())
    }

    fn saw(&mut self, statement: &Stmt, sides: Option<Sides>) {
        let line = line_at(self.body_text, usize::from(statement.range().start()));
        self.seen
            .push(sides.zip(line).map(|((check, left, right), line)| Seen {
                line,
                check,
                left,
                right,
            }));
    }

    /// Whether an unread `expression` still returns to the test: it calls
    /// nothing but the changed function.
    fn stays(&self, expression: &Expr, names: &Names) -> bool {
        let mut stays = true;
        super::walk_expr(expression, &mut |part| {
            if let Expr::Call(call) = part {
                stays &= !matches!(call.func.as_ref(), Expr::Name(name)
                    if self.unread.contains(name.id.as_str()))
                    && self
                        .run
                        .subject
                        .is_some_and(|subject| subject.is_called(call, names));
            }
        });
        stays
    }

    /// The sides of `a == b` and `a is b`, or a boolean result and the one
    /// that passes.
    fn condition(&mut self, test: &Expr, names: &Names) -> Option<Sides> {
        match test {
            Expr::Compare(compare) => {
                let ([op], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice())
                else {
                    return None;
                };
                let check = match op {
                    ast::CmpOp::Eq => Check::Equal,
                    ast::CmpOp::Is => Check::Identical,
                    _ => return None,
                };
                Some((
                    check,
                    self.value(&compare.left, names)?,
                    self.value(right, names)?,
                ))
            }
            Expr::UnaryOp(unary) if matches!(unary.op, ast::UnaryOp::Not) => {
                self.boolean(&unary.operand, names, false)
            }
            other => self.boolean(other, names, true),
        }
    }

    /// A call or a local that gives `True` or `False`.
    fn boolean(&mut self, of: &Expr, names: &Names, passes: bool) -> Option<Sides> {
        if !matches!(of, Expr::Call(_) | Expr::Name(_)) {
            return None;
        }
        match self.value(of, names)? {
            value @ Value::Bool(_) => Some((Check::Identical, value, Value::Bool(passes))),
            _ => None,
        }
    }

    /// `self.assertEqual(a, b)` and its kind. The outer `None` is a call that
    /// may leave the test.
    fn unittest_call(&mut self, call: &ast::ExprCall, names: &Names) -> Option<Option<Sides>> {
        let Expr::Attribute(method) = call.func.as_ref() else {
            return None;
        };
        let on_self = matches!(method.value.as_ref(), Expr::Name(name)
            if name.id.as_str() == "self" && !names.contains_key("self"));
        let method = method.attr.as_str();
        if !self.unittest || !on_self || !method.starts_with("assert") {
            return None;
        }
        let mut read = || match (method, call.args.as_slice()) {
            ("assertEqual" | "assertEquals", [left, right] | [left, right, _]) => Some((
                Check::Equal,
                self.value(left, names)?,
                self.value(right, names)?,
            )),
            ("assertIs", [left, right] | [left, right, _]) => Some((
                Check::Identical,
                self.value(left, names)?,
                self.value(right, names)?,
            )),
            ("assertIsNone", [of] | [of, _]) => {
                Some((Check::Identical, self.value(of, names)?, Value::None))
            }
            ("assertTrue", [of] | [of, _]) => self.boolean(of, names, true),
            ("assertFalse", [of] | [of, _]) => self.boolean(of, names, false),
            _ => None,
        };
        Some(read())
    }
}

fn passes(seen: &Seen) -> Option<bool> {
    let op = match seen.check {
        Check::Equal => ast::CmpOp::Eq,
        Check::Identical => ast::CmpOp::Is,
    };
    builtins::compare(&op, &seen.left, &seen.right)
}

type Shown = (usize, Option<String>, Option<String>);

/// The assertion's line and both observed values, when it passes on exactly
/// one version and one side is the same on both.
fn separated(before: &Seen, after: &Seen) -> Option<Shown> {
    if before.line != after.line || before.check != after.check {
        return None;
    }
    if passes(before)? == passes(after)? {
        return None;
    }
    let (old, new) = match (
        before.left.equals(&after.left)?,
        before.right.equals(&after.right)?,
    ) {
        (false, true) => (&before.left, &after.left),
        (true, false) => (&before.right, &after.right),
        _ => return None,
    };
    let shown = |value: &Value| value.repr().filter(|text| text.len() <= SHOWN);
    Some((before.line, shown(old), shown(new)))
}
