//! The reading of [`super::equal_answers`] for a `@property` read on an
//! object the test builds (#22970).
//!
//! ```python
//! class Box:
//!     def __init__(self, width):
//!         self.width = width
//!
//!     @property
//!     def room(self):
//!         return max(self.width - 4, 8)   # was: max(self.width - 4, 10)
//!
//! def test_room():
//!     box = Box(40)
//!     assert box.room == 36
//! ```
//!
//! Both versions give `36` for `Box(40)`, so the exact assertion notices
//! nothing. The getter runs on the object as `methods.rs` builds it for a
//! method, once per version, for every object the tests build with values
//! they spell.
//!
//! A read is an attribute, not a call, so the call reader does not see it.
//! This one reads only a test body of plain statements: names bound to values
//! or to `Class(...)`, asserts and `self.assert*` calls. Such an object may
//! only have the property and the attributes `__init__` stores read. Any other
//! use of the class, of the object or of the property's name, an import from
//! another project module, a fixture, a helper or code that runs outside the
//! test keeps the credit. So does any use of the class in its module outside
//! its own body.

use super::super::super::module_constants::visit_exprs_in_statements;
use super::super::super::module_parse::parse_module_shared;
use super::super::super::module_value::names_stdlib_module;
use super::super::super::owner_result_field::dedent;
use super::super::super::related_tests::{
    PythonRelatedCandidate, import_source_module_matches_owner,
};
use super::super::super::term_activation::PythonTermEvidence;
use super::super::super::{PythonOwner, PythonTest};
use super::super::methods::{Arguments, Given};
use super::super::telling_input::telling_input;
use super::super::witness::{Subject, may_replace, rows, spellings, with_versions};
use super::super::{Answer, BTreeMap, BTreeSet, Module, Names, Run, Value, WitnessSite, walk_expr};
use super::{SHOWN, asserts, same};
use crate::domain::ValueContext;
use crate::value_origins::LocatedValueFact as ValueFact;
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};

/// Property reads run per finding. A test with more keeps the credit.
const MAX_READS: usize = 256;
/// Parametrize rows one test may give.
const MAX_ROWS: usize = 8;

/// Whether every related test reads the property only on objects it builds
/// with values it spells, and each read gets one answer from both versions,
/// while some other object would tell them apart.
pub(super) fn property_answers(
    owner: &PythonOwner,
    site: WitnessSite<'_>,
    candidates: &[PythonRelatedCandidate<'_>],
    (owners, tests): (&[PythonOwner], &[&PythonTest]),
    changed_lines: [&str; 2],
) -> Option<PythonTermEvidence> {
    let class = owner.class_path.as_str();
    // Another file of the project names the class or reads the property.
    if owner.used_otherwise
        || class_named_outside_its_body(site.source, class)?
        || candidates.iter().any(|candidate| {
            !tests
                .iter()
                .any(|test| test.file == candidate.test.file && test.line == candidate.test.line)
        })
    {
        return None;
    }
    let module = owners
        .iter()
        .find(|module| module.is_module_owner() && module.file == owner.file)?;
    let (seen, raises, shown) = with_versions(owner, site, |old, new| {
        let fields = stored_fields(site.source, class)?;
        let mut reader = Reader {
            owner,
            fields: &fields,
            old,
            new,
            read: BTreeSet::new(),
            seen: Vec::new(),
            given: Vec::new(),
            raises: false,
        };
        for test in tests {
            let related = candidates.iter().any(|candidate| {
                candidate.test.file == test.file && candidate.test.line == test.line
            });
            reader.test(test, related)?;
        }
        // A test imports the class; `spellings` holds that import to the
        // owner's module.
        let rebound = |name: &String| module.foreign_writes.may_rebind(name, &owner.file);
        let replaced =
            |name: &String| rebound(name) || tests.iter().any(|test| may_replace(test, name));
        let names = [class.to_string(), owner.name.clone()];
        if reader.seen.is_empty() || reader.read.iter().any(replaced) || names.iter().any(rebound) {
            return None;
        }
        let telling = telling_input(owner, (old, new), &reader.given, &changed_lines)?;
        Some((reader.seen, reader.raises, telling.shown))
    })?;
    let example = seen
        .iter()
        .find(|fact| fact.value.len() <= SHOWN)
        .map(|fact| format!(" (`{}` with both)", fact.value))
        .unwrap_or_default();
    let next = shown
        .as_ref()
        .map(|(_, results)| format!("; {results}"))
        .unwrap_or_default();
    let same = if raises {
        "ends the same way"
    } else {
        "gives the same value"
    };
    let alike = format!(
        "every related read of `{}` {same} with the old line and with the new one",
        owner.name
    );
    let mut observed_values = seen;
    crate::analysis::classify::sort_value_facts(&mut observed_values);
    observed_values.dedup();
    Some(PythonTermEvidence {
        discriminator: shown.map(|(input, _)| input),
        observed_values,
        reason: format!("{alike}{example}{next}"),
        infection: format!("Related tests reach the changed line, but {alike}."),
    })
}

/// Whether the module's source spells the class's name outside the class's
/// own lines: a factory, a subclass, a patch or an instance made at import.
/// `None` when it does not parse.
fn class_named_outside_its_body(source: &str, class: &str) -> Option<bool> {
    let parsed = parse_module_shared(std::path::Path::new("owner.py"), source).ok()?;
    let Mod::Module(module) = parsed.as_ref() else {
        return None;
    };
    let mut outside = String::new();
    let mut at = 0;
    for statement in &module.body {
        if let Stmt::ClassDef(definition) = statement
            && definition.name.as_str() == class
        {
            let start = usize::from(definition.range().start());
            outside.push_str(source.get(at..start)?);
            outside.push('\n');
            at = usize::from(definition.range().end());
        }
    }
    outside.push_str(source.get(at..)?);
    Some(words(&outside).any(|word| word == class))
}

/// The attributes the class's `__init__` stores on `self` that the class
/// does not also define.
fn stored_fields(source: &str, class: &str) -> Option<BTreeSet<String>> {
    let parsed = parse_module_shared(std::path::Path::new("owner.py"), source).ok()?;
    let Mod::Module(module) = parsed.as_ref() else {
        return None;
    };
    let class = module.body.iter().find_map(|statement| match statement {
        Stmt::ClassDef(definition) if definition.name.as_str() == class => Some(definition),
        _ => None,
    })?;
    let mut defined = BTreeSet::new();
    let mut init = None;
    for statement in &class.body {
        match statement {
            Stmt::FunctionDef(function) => {
                defined.insert(function.name.as_str());
                if function.name.as_str() == "__init__" {
                    init = Some(function);
                }
            }
            Stmt::AsyncFunctionDef(function) => {
                defined.insert(function.name.as_str());
            }
            Stmt::Assign(assign) => {
                for target in &assign.targets {
                    if let Expr::Name(name) = target {
                        defined.insert(name.id.as_str());
                    }
                }
            }
            Stmt::AnnAssign(assign) => {
                if let Expr::Name(name) = assign.target.as_ref() {
                    defined.insert(name.id.as_str());
                }
            }
            _ => {}
        }
    }
    let mut fields = BTreeSet::new();
    for statement in &init?.body {
        if let Stmt::Assign(assign) = statement {
            for target in &assign.targets {
                if let Expr::Attribute(attribute) = target
                    && !defined.contains(attribute.attr.as_str())
                {
                    fields.insert(attribute.attr.to_string());
                }
            }
        }
    }
    Some(fields)
}

/// The identifiers of a text.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|word| !word.is_empty())
}

struct Reader<'r, 'a> {
    owner: &'r PythonOwner,
    fields: &'r BTreeSet<String>,
    old: &'r Module<'a>,
    new: &'r Module<'a>,
    /// The module names the runs read.
    read: BTreeSet<String>,
    seen: Vec<ValueFact>,
    /// What each object read is built from.
    given: Vec<Given>,
    raises: bool,
}

/// One test body read once per row.
struct Body<'b> {
    test: &'b PythonTest,
    text: &'b str,
    subject: Subject<'b>,
    /// Where the reads start that stand alone on one side of `==`.
    compared: BTreeSet<usize>,
}

/// What one pass over a body found.
#[derive(Default, PartialEq)]
struct Found {
    reads: usize,
    built: usize,
}

impl Reader<'_, '_> {
    /// Reads `test`. `None` keeps the credit.
    fn test(&mut self, test: &PythonTest, related: bool) -> Option<()> {
        let class = self.owner.class_path.as_str();
        let name = self.owner.name.as_str();
        let rebinding = &test.constant_rebinding;
        // Code outside the test body may build or change an object.
        if !test.fixture_defs.is_empty()
            || !test.value_helpers.is_empty()
            || rebinding.setup_reach
            || rebinding.implicit_reach
            || rebinding
                .outside_test_names
                .as_deref()
                .is_none_or(|names| names.iter().any(|known| known == class || known == name))
            || !imports_closed(test, self.owner)
        {
            return None;
        }
        let text = dedent(&test.body_text);
        let spelled = spellings(self.owner, test);
        let class_words: BTreeSet<&str> = std::iter::once(class)
            .chain(
                spelled
                    .iter()
                    .flat_map(|spelled| spelled.names.iter().map(String::as_str)),
            )
            .collect();
        let count =
            |wanted: &dyn Fn(&str) -> bool| words(&text).filter(|word| wanted(word)).count();
        let (named, built) = (
            count(&|word| word == name),
            count(&|word| class_words.contains(word)),
        );
        if named == 0 && built == 0 {
            // A related test that spells neither may reach the property in a
            // way this reading does not follow.
            return (!related).then_some(());
        }
        let spelled = spelled?;
        if rebinding.assigns_attribute(name) {
            return None;
        }
        let parsed = parse_module_shared(&test.file, &text).ok()?;
        let Mod::Module(module) = parsed.as_ref() else {
            return None;
        };
        let [Stmt::FunctionDef(function)] = module.body.as_slice() else {
            return None;
        };
        let rows = rows(test, MAX_ROWS + 1);
        if rows.is_empty() || rows.len() > MAX_ROWS {
            return None;
        }
        let body = Body {
            test,
            text: &text,
            subject: spelled.subject(self.owner),
            compared: compared_reads(&function.body, name),
        };
        for row in &rows {
            let found = self.body(&function.body, &body, row)?;
            // Every spelling of the property and of the class was read.
            if found
                != (Found {
                    reads: named,
                    built,
                })
            {
                return None;
            }
        }
        Some(())
    }

    /// Reads the statements once with `row`.
    fn body(&mut self, statements: &[Stmt], within: &Body<'_>, row: &Names) -> Option<Found> {
        let mut names = row.clone();
        names.retain(|_, value| !value.holds_container());
        let mut objects: BTreeMap<String, Arguments> = BTreeMap::new();
        let mut found = Found::default();
        for statement in statements {
            match statement {
                Stmt::Assign(assign) => {
                    let [Expr::Name(target)] = assign.targets.as_slice() else {
                        return None;
                    };
                    let target = target.id.to_string();
                    if let Expr::Call(call) = assign.value.as_ref()
                        && within.subject.is_called(call, &names)
                    {
                        let given = self.arguments(call, &names)?;
                        found.built += 1;
                        names.remove(&target);
                        objects.insert(target, given);
                        continue;
                    }
                    self.reads(&assign.value, within, (&names, &objects), &mut found)?;
                    let value = self.value(&assign.value, &names);
                    objects.remove(&target);
                    names.remove(&target);
                    if let Some(value) = value.filter(|value| !value.holds_container()) {
                        names.insert(target, value);
                    }
                }
                Stmt::Assert(assertion) => {
                    self.reads(&assertion.test, within, (&names, &objects), &mut found)?;
                    if let Some(message) = &assertion.msg {
                        self.reads(message, within, (&names, &objects), &mut found)?;
                    }
                }
                Stmt::Expr(expression) => match expression.value.as_ref() {
                    Expr::Constant(_) => {}
                    Expr::Call(call) if asserts(call) => {
                        self.reads(&expression.value, within, (&names, &objects), &mut found)?;
                    }
                    _ => return None,
                },
                Stmt::Pass(_) => {}
                _ => return None,
            }
        }
        Some(found)
    }

    /// Runs every property read in `expression` on both versions. `None`
    /// where the expression uses an object or the class otherwise, or calls
    /// something that may change one.
    fn reads(
        &mut self,
        expression: &Expr,
        within: &Body<'_>,
        (names, objects): (&Names, &BTreeMap<String, Arguments>),
        found: &mut Found,
    ) -> Option<()> {
        let name = self.owner.name.as_str();
        let built = |receiver: &Expr| match receiver {
            Expr::Call(call) => within.subject.is_called(call, names),
            Expr::Name(object) => objects.contains_key(object.id.as_str()),
            _ => false,
        };
        let mut sites: Vec<ast::ExprAttribute> = Vec::new();
        let mut receivers = BTreeSet::new();
        let mut closed = true;
        walk_expr(expression, &mut |part| {
            if let Expr::Attribute(attribute) = part
                && built(&attribute.value)
            {
                receivers.insert(usize::from(attribute.value.range().start()));
                found.built += usize::from(matches!(attribute.value.as_ref(), Expr::Call(_)));
                if attribute.attr.as_str() == name {
                    sites.push(attribute.clone());
                } else {
                    closed &= self.fields.contains(attribute.attr.as_str());
                }
            }
        });
        let site_starts: BTreeSet<usize> = sites
            .iter()
            .map(|site| usize::from(site.range().start()))
            .collect();
        walk_expr(expression, &mut |part| match part {
            Expr::Name(object) if objects.contains_key(object.id.as_str()) => {
                closed &= receivers.contains(&usize::from(part.range().start()));
            }
            Expr::Call(call) => {
                let start = usize::from(part.range().start());
                closed &= if within.subject.is_called(call, names) {
                    receivers.contains(&start)
                } else {
                    asserts(call)
                        || plain_builtin(call, names)
                        || matches!(call.func.as_ref(), Expr::Attribute(method)
                            if matches!(method.value.as_ref(), Expr::Constant(_))
                                || site_starts.contains(&usize::from(method.value.range().start())))
                };
            }
            Expr::Lambda(_)
            | Expr::ListComp(_)
            | Expr::SetComp(_)
            | Expr::DictComp(_)
            | Expr::GeneratorExp(_)
            | Expr::NamedExpr(_)
            | Expr::Await(_)
            | Expr::Yield(_)
            | Expr::YieldFrom(_) => closed = false,
            _ => {}
        });
        if !closed {
            return None;
        }
        for site in sites {
            if self.seen.len() >= MAX_READS {
                return None;
            }
            let object = match site.value.as_ref() {
                Expr::Call(call) => self.arguments(call, names)?,
                Expr::Name(object) => objects.get(object.id.as_str())?.clone(),
                _ => return None,
            };
            found.reads += 1;
            self.read_one(&site, within, object)?;
        }
        Some(())
    }

    /// `None` when the read has two answers or none.
    fn read_one(
        &mut self,
        site: &ast::ExprAttribute,
        within: &Body<'_>,
        object: Arguments,
    ) -> Option<()> {
        let given = Given {
            object: Some(object),
            call: (Vec::new(), Vec::new()),
        };
        let mut answer = |module: &Module<'_>| {
            let (answer, read) = module.answer(self.owner, &given)?;
            self.read.extend(read);
            Some(answer)
        };
        let (old, new) = (answer(self.old)?, answer(self.new)?);
        let at = usize::from(site.range().start());
        let alike = if within.compared.contains(&at) {
            old.alike(&new, |old, new| old.equals(new) == Some(true))
        } else {
            old.alike(&new, same)
                && !matches!(&new, Answer::Returned(value) if value.holds_container())
        };
        if !alike {
            return None;
        }
        let line = within.text.get(..at)?.matches('\n').count() + within.test.line;
        let written = within.text.get(at..usize::from(site.range().end()))?;
        let text = written.split_whitespace().collect::<Vec<_>>().join(" ");
        let shown = given.text(self.owner).unwrap_or_else(|| text.clone());
        self.raises |= matches!(new, Answer::Raised(_));
        self.seen.push(ValueFact {
            file: Some(within.test.file.clone()),
            line,
            text,
            value: match (&new, new.repr()) {
                (Answer::Returned(_), Some(value)) => format!("{shown} == {value}"),
                (Answer::Raised(_), Some(raised)) => format!("{shown} raises {raised}"),
                (_, None) => shown,
            },
            context: ValueContext::FunctionArgument,
        });
        self.given.push(given);
        Some(())
    }

    /// The values a construction is given.
    fn arguments(&mut self, call: &ast::ExprCall, names: &Names) -> Option<Arguments> {
        let positional = call
            .args
            .iter()
            .map(|argument| match argument {
                Expr::Starred(_) => None,
                argument => self.value(argument, names),
            })
            .collect::<Option<Vec<_>>>()?;
        let keywords = call
            .keywords
            .iter()
            .map(|keyword| {
                Some((
                    keyword.arg.as_ref()?.to_string(),
                    self.value(&keyword.value, names)?,
                ))
            })
            .collect::<Option<Vec<_>>>()?;
        Some((positional, keywords))
    }

    /// The value of a test's own expression.
    fn value(&mut self, expression: &Expr, names: &Names) -> Option<Value> {
        let nothing = Module::read("", &[]);
        let mut run = Run::new(&nothing);
        let value = run.value(expression, names)?;
        self.read.extend(run.read);
        Some(value)
    }
}

/// `len(...)` and its kind under their own names, which read their argument.
fn plain_builtin(call: &ast::ExprCall, names: &Names) -> bool {
    matches!(call.func.as_ref(), Expr::Name(name)
    if !names.contains_key(name.id.as_str())
        && matches!(
            name.id.as_str(),
            "len" | "str" | "repr" | "int" | "float" | "bool" | "abs" | "round" | "sorted"
                | "list" | "tuple" | "min" | "max" | "sum"
        ))
}

/// Whether every import of the test is the standard library's, pytest's, or
/// one from the owner's own module.
fn imports_closed(test: &PythonTest, owner: &PythonOwner) -> bool {
    test.imports.iter().all(|import| {
        let from_import = !import.source_module.is_empty();
        let module = if from_import {
            import.source_module.as_str()
        } else {
            import.imported.as_str()
        };
        let trusted =
            names_stdlib_module(module) || module == "pytest" || module.starts_with("pytest.");
        (from_import && import_source_module_matches_owner(import, owner, &test.file))
            || (import.alias == import.imported && trusted)
    })
}

/// Where the reads of `name` start that stand alone on one side of an `==`,
/// a `!=` or an `assertEqual`.
fn compared_reads(body: &[Stmt], name: &str) -> BTreeSet<usize> {
    let mut starts = BTreeSet::new();
    let mut side = |side: &Expr| {
        if let Expr::Attribute(attribute) = side
            && attribute.attr.as_str() == name
        {
            starts.insert(usize::from(attribute.range().start()));
        }
    };
    visit_exprs_in_statements(body, &mut |part| match part {
        Expr::Compare(compare)
            if matches!(compare.ops.as_slice(), [ast::CmpOp::Eq | ast::CmpOp::NotEq]) =>
        {
            side(&compare.left);
            compare.comparators.iter().for_each(&mut side);
        }
        Expr::Call(call)
            if asserts(call)
                && matches!(call.func.as_ref(), Expr::Attribute(method)
                    if matches!(method.attr.as_str(), "assertEqual" | "assertNotEqual")) =>
        {
            call.args.iter().take(2).for_each(&mut side);
        }
        _ => {}
    });
    starts
}

#[cfg(test)]
mod tests;
