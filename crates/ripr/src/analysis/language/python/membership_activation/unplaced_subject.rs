//! A membership subject no call row carries: a local read from the process
//! environment (#17643), or an attribute of an object a test passes (#17686).
//!
//! The value comes from what a test sets up, not from an argument of the
//! owner call. The tests are therefore read as text, in one direction only:
//!
//! - a test that spells every altered member as a literal may well place it,
//!   so the rule does not engage and the other rules' verdict stands. That is
//!   also how the finding clears once the advised case is written (#17706);
//! - a test whose inputs come from somewhere this read does not follow (a
//!   named table, `HTTPStatus.X`, an imported builder, a computed value) may
//!   place it too. Credit is withheld, and no member is named, because the
//!   advised case may already exist;
//! - otherwise no related test can place the member, and the finding names it.

use super::super::PythonOwner;
use super::super::PythonTest;
use super::super::admission::PYTEST_BUILTIN_FIXTURES;
use super::super::boundary::{BoundaryActivation, PythonBoundaryEvidence};
use super::super::guard_activation::owner_binding_lines;
use super::super::module_constants::{visit_exprs_in_statements, visit_statements};
use super::super::owner_result_field::dedent;
use super::super::property_read::class_constructor_parameter;
use super::super::related_tests::PythonRelatedCandidate;
use super::super::source_facts::parse_module_result;
use super::super::source_utils::{SourceText, text_for_range};
use super::super::truthiness_swap::strip_trailing_comment;
use super::{Member, Scalar, Site, scalar, subject_text};
use rustpython_parser::ast::{Expr, ExprContext, Mod, Ranged, Stmt};
use std::collections::BTreeSet;
use std::path::Path;

/// Builtins that carry their argument through; any other bare call of a name
/// the test's own text does not define is an unread builder.
const READ_BUILTINS: [&str; 12] = [
    "bool",
    "bytes",
    "dict",
    "float",
    "int",
    "isinstance",
    "len",
    "list",
    "print",
    "str",
    "tuple",
    "type",
];

/// Module roots whose attributes are not test inputs (`os.environ`).
const INERT_ROOTS: [&str; 5] = ["mock", "os", "pytest", "sys", "unittest"];

/// What the related tests spell.
#[derive(Default)]
struct Spelled {
    literals: Vec<Scalar>,
    /// Some value reaches the test from text this read does not follow.
    opaque: bool,
}

impl Spelled {
    fn holds(&self, member: &Member) -> bool {
        // A test spells the value before the owner's own normalization
        // (`"Y"` under `value.casefold()`).
        self.literals
            .iter()
            .any(|literal| match (literal, &member.value) {
                (Scalar::Text(left), Some(Scalar::Text(right))) => {
                    left.trim().eq_ignore_ascii_case(right.trim())
                }
                (left, right) => Some(left) == right.as_ref(),
            })
    }

    /// Reads the names of the methods and functions `body` calls as spelled.
    fn called_names(&mut self, body: &str) {
        let source = dedent(body);
        if let Ok(Mod::Module(module)) = parse_module_result(Path::new("test.py"), &source) {
            visit_exprs_in_statements(&module.body, &mut |expr| {
                if let Expr::Call(call) = expr
                    && let Expr::Attribute(attribute) = call.func.as_ref()
                {
                    self.literals.push(Scalar::Text(attribute.attr.to_string()));
                }
            });
        }
    }

    fn read_test(&mut self, owner: &PythonOwner, test: &PythonTest) {
        let mut texts = vec![test.body_text.as_str()];
        texts.extend(test.fixture_defs.iter().map(|def| def.body_text.as_str()));
        texts.extend(test.value_helpers.iter().map(|def| def.body_text.as_str()));
        texts.extend(test.replacing_helpers.iter().map(String::as_str));
        self.opaque |= inputs_outside_text(test);
        // The case rows sit in the decorator, outside `body_text`.
        let rows = test.parametrize.iter().flat_map(|table| &table.cases);
        texts.extend(rows.flat_map(|case| case.values().map(String::as_str)));
        let texts: Vec<String> = texts.into_iter().map(dedent).collect();
        let modules: Vec<_> = texts
            .iter()
            .map(|text| (text, parse_module_result(Path::new("test.py"), text)))
            .collect();
        // Names a call may use without leaving what is read here.
        let mut known: BTreeSet<String> = READ_BUILTINS
            .iter()
            .map(ToString::to_string)
            .chain([owner.name.clone()])
            .collect();
        for (_, module) in &modules {
            if let Ok(Mod::Module(module)) = module {
                visit_statements(&module.body, &mut |stmt| match stmt {
                    Stmt::FunctionDef(def) => _ = known.insert(def.name.to_string()),
                    Stmt::AsyncFunctionDef(def) => _ = known.insert(def.name.to_string()),
                    _ => {}
                });
            }
        }
        let fixtures: BTreeSet<&str> = test
            .fixture_defs
            .iter()
            .map(|def| def.name.as_str())
            .chain(test.direct_parametrized.iter().map(String::as_str))
            .collect();
        for (text, module) in &modules {
            match module {
                Ok(Mod::Module(module)) => self.read_body(text, &module.body, &known, &fixtures),
                _ => self.opaque = true,
            }
        }
    }

    fn read_body(
        &mut self,
        source: &str,
        body: &[Stmt],
        known: &BTreeSet<String>,
        fixtures: &BTreeSet<&str>,
    ) {
        let text = SourceText::new(source);
        let mut own: BTreeSet<String> = BTreeSet::new();
        // A callee is not an input: `client.get(...)`, `pytest.mark.x(...)`.
        let mut callees: BTreeSet<(usize, usize)> = BTreeSet::new();
        // Functions called by bare name; what an unknown one returns is unread.
        let mut functions: BTreeSet<(usize, usize)> = BTreeSet::new();
        visit_exprs_in_statements(body, &mut |expr| match expr {
            Expr::Name(name) if !matches!(name.ctx, ExprContext::Load) => {
                own.insert(name.id.to_string());
            }
            Expr::Call(call) => {
                let mut callee = call.func.as_ref();
                functions.insert(span(callee));
                loop {
                    callees.insert(span(callee));
                    match callee {
                        Expr::Attribute(attribute) => callee = attribute.value.as_ref(),
                        _ => break,
                    }
                }
            }
            _ => {}
        });
        visit_exprs_in_statements(body, &mut |expr| match expr {
            Expr::Constant(_) => {
                let spelled = text_for_range(&text, expr.range());
                self.literals.extend(scalar(spelled.trim()));
            }
            // A computed value may be the member under another spelling.
            Expr::BinOp(_) | Expr::JoinedStr(_) => self.opaque = true,
            Expr::Name(name) if matches!(name.ctx, ExprContext::Load) => {
                let id = name.id.as_str();
                let class_like = id.starts_with(|ch: char| ch.is_uppercase())
                    && id.contains(|ch: char| ch.is_lowercase());
                let receiver = callees.contains(&span(expr)) && !functions.contains(&span(expr));
                if !(own.contains(id)
                    || known.contains(id)
                    || fixtures.contains(id)
                    || class_like
                    || INERT_ROOTS.contains(&id)
                    || receiver)
                {
                    self.opaque = true;
                }
            }
            Expr::Attribute(attribute) if !callees.contains(&span(expr)) => {
                // `HTTPStatus.BAD_GATEWAY`, `settings.LIMIT`.
                let name = attribute.attr.as_str();
                if !name.contains(|ch: char| ch.is_lowercase()) {
                    self.opaque = true;
                }
            }
            _ => {}
        });
    }
}

/// Whether something this read cannot see may hand `test` an input: a case
/// table that is not all literals, a decorator other than a pytest mark
/// (`@mock.patch.dict(os.environ, {"X": "y"})`), a fixture whose definition is
/// not attached, or setup the runner performs without the test naming it.
fn inputs_outside_text(test: &PythonTest) -> bool {
    let attached = |name: &str| {
        PYTEST_BUILTIN_FIXTURES.contains(&name)
            || test.fixture_defs.iter().any(|def| def.name == name)
    };
    let tabled = test.parametrized || !test.parametrize_argnames.is_empty();
    let rebinding = &test.constant_rebinding;
    let in_class = test.qualified_name != test.name;
    (tabled
        && test
            .parametrize
            .as_ref()
            .is_none_or(|table| table.dropped_expected_failures))
        || !test.generated_inputs.is_empty()
        || !test.unsettled_indirect.is_empty()
        || test
            .decorators
            .iter()
            .any(|name| !name.starts_with("pytest.mark.") || name == "pytest.mark.usefixtures")
        || test
            .fixtures
            .iter()
            .any(|name| !test.direct_parametrized.contains(name) && !attached(name))
        || test.fixture_defs.iter().any(|def| {
            def.extra_decorators
                || !fixture_parameters(&def.body_text)
                    .is_some_and(|names| names.iter().all(|name| attached(name)))
        })
        || rebinding.setup_reach
        || rebinding.opaque
        || rebinding.module_opaque
        || (in_class && rebinding.header_reach)
}

/// The parameter names of the fixture `body` defines; None when unread.
fn fixture_parameters(body: &str) -> Option<Vec<String>> {
    let source = dedent(body);
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("test.py"), &source) else {
        return None;
    };
    let args = match module.body.as_slice() {
        [Stmt::FunctionDef(def)] => &def.args,
        [Stmt::AsyncFunctionDef(def)] => &def.args,
        _ => return None,
    };
    Some(
        args.posonlyargs
            .iter()
            .chain(&args.args)
            .chain(&args.kwonlyargs)
            .map(|arg| arg.def.arg.to_string())
            .collect(),
    )
}

fn span(expr: &Expr) -> (usize, usize) {
    (usize::from(expr.start()), usize::from(expr.end()))
}

/// Read the related tests against `altered`, starting from what `spelled`
/// already holds. `placed` answers for a member
/// the owner itself can supply. None when every altered member is spelled.
fn unplaced_gap(
    owner: &PythonOwner,
    site: &Site,
    altered: &[Member],
    placed: impl Fn(&Member) -> bool,
    mut spelled: Spelled,
    related_candidates: &[PythonRelatedCandidate<'_>],
    (source, unread, advice): (String, &str, impl Fn(&Member) -> String),
) -> Option<PythonBoundaryEvidence> {
    for candidate in related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        spelled.read_test(owner, candidate.test);
    }
    let first = altered
        .iter()
        .find(|member| !placed(member) && !spelled.holds(member))?;
    let subject = subject_text(site);
    let edit = format!(
        "The edit changes the members of a literal `{subject} {}` collection whose subject {source}",
        if site.negated { "not in" } else { "in" },
    );
    Some(if spelled.opaque {
        PythonBoundaryEvidence {
            activation: BoundaryActivation::UnreadInput,
            observed_calls: Default::default(),
            discriminator: None,
            observed_values: Vec::new(),
            reason: format!(
                "{edit}, and static evidence does not read {unread}, so whether a test already uses {} is not established",
                first.text
            ),
        }
    } else {
        PythonBoundaryEvidence {
            activation: BoundaryActivation::Missing,
            observed_calls: Default::default(),
            discriminator: Some(format!("{subject} == {}", first.text)),
            observed_values: Vec::new(),
            reason: format!(
                "{edit}, and no related test spells {}. Add a test case {}",
                first.text,
                advice(first)
            ),
        }
    })
}

/// The gap for a subject read from the process environment by `read`. The
/// read's own default (`os.environ.get("X", "1")`, or `None`) is a value a
/// test that sets nothing already uses.
pub(super) fn environment_gap(
    owner: &PythonOwner,
    site: &Site,
    altered: &[Member],
    read: &str,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<PythonBoundaryEvidence> {
    let subject = subject_text(site);
    let defaults = format!("_{read}");
    let mut own = Spelled::default();
    if let Ok(Mod::Module(module)) = parse_module_result(Path::new("owner.py"), &defaults) {
        let text = SourceText::new(&defaults);
        visit_exprs_in_statements(&module.body, &mut |expr| {
            if let Expr::Call(call) = expr {
                let given = call
                    .args
                    .iter()
                    .skip(1)
                    .chain(call.keywords.iter().map(|keyword| &keyword.value));
                own.literals
                    .extend(given.filter_map(|arg| scalar(&text_for_range(&text, arg.range()))));
            }
        });
    }
    unplaced_gap(
        owner,
        site,
        altered,
        |member| own.holds(member) || member.value == Some(Scalar::None),
        Spelled::default(),
        related_candidates,
        (
            format!("`{}` is read from the environment", site.parameter),
            "every environment value the related tests set",
            |member: &Member| format!("whose environment makes `{subject}` equal {}", member.text),
        ),
    )
}

/// The right-hand side of the one binding of `subject`, when the owner binds
/// that local exactly once, before the comparison on line index
/// `compare_index`, to a read of the process environment:
/// `os.environ.get(...)`, `os.getenv(...)` or `os.environ[...]`, optionally
/// followed by a method chain.
pub(super) fn environment_read(
    owner: &PythonOwner,
    owner_source: &str,
    compare_index: usize,
    subject: &str,
) -> Option<String> {
    let bindings = owner_binding_lines(owner_source, owner, subject);
    let [(index, line)] = bindings.as_slice() else {
        return None;
    };
    if *index >= compare_index {
        return None;
    }
    let rest = line.strip_prefix(subject)?.trim_start();
    // An annotated binding (`value: str = os.environ.get(...)`) binds the
    // same value; skip the annotation up to its `=`.
    let binding = match rest.strip_prefix(':') {
        Some(annotated) => annotated.get(annotated.find('=')?..)?,
        None => rest,
    };
    reads_only_environment(binding).then(|| strip_trailing_comment(binding).to_string())
}

/// Whether `rest` (starting at the binding's `=`) assigns a read of the
/// process environment and nothing else. The whole right-hand side must be
/// the read, optionally followed by a method chain: a conditional, a boolean
/// or arithmetic operator, or a tuple can select a value tests pass
/// directly (`os.getenv("X") if from_env else supplied`), so the rule
/// abstains on those.
fn reads_only_environment(rest: &str) -> bool {
    let Some(value) = rest.strip_prefix('=') else {
        return false;
    };
    let value = value.trim_start();
    !value.starts_with('=')
        && ["os.environ.get(", "os.getenv(", "os.environ["]
            .iter()
            .any(|read| value.starts_with(read))
        && single_expression_chain(value)
}

/// Whether `value` is one call/subscript chain (`a.b(...)[...].c()`) with
/// nothing after it but an optional comment. Bracket contents and string
/// literals are skipped; outside them only name characters and `.` may
/// appear. A chain still open at the end of the line (a call continued on
/// the next line) is not read.
fn single_expression_chain(value: &str) -> bool {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (at, ch) in value.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => match depth.checked_sub(1) {
                Some(outer) => depth = outer,
                None => return false,
            },
            _ if depth > 0 => {}
            c if c.is_alphanumeric() || c == '_' || c == '.' => {}
            c if c.is_whitespace() => {
                let tail = value[at..].trim_start();
                return tail.is_empty() || tail.starts_with('#');
            }
            '#' => return true,
            _ => return false,
        }
    }
    depth == 0 && quote.is_none()
}

/// The gap for a subject that is an attribute of an owner parameter. A
/// member is named only when every owner call in the related tests builds the
/// object in place from a class of the owner's module that stores one
/// constructor argument in the attribute; any other object
/// (`RequestFactory().get("/")`, a class of another module) may already carry
/// the member, so credit is withheld without naming one.
pub(super) fn attribute_gap(
    owner: &PythonOwner,
    owner_source: &str,
    site: &Site,
    altered: &[Member],
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<PythonBoundaryEvidence> {
    let subject = subject_text(site);
    let attribute = subject.strip_prefix(&format!("{}.", site.parameter))?;
    let mut read = Spelled::default();
    for candidate in related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        read.opaque |= !builds_every_object(owner, owner_source, site, attribute, candidate.test);
        // `client.get("/")` spells the request method it uses.
        read.called_names(&candidate.test.body_text);
    }
    unplaced_gap(
        owner,
        site,
        altered,
        |_| false,
        read,
        related_candidates,
        (
            format!("is an attribute of `{}`", site.parameter),
            "every object the related tests pass",
            |member: &Member| {
                format!(
                    "whose `{}` has `{subject}` equal to {}",
                    site.parameter, member.text
                )
            },
        ),
    )
}

/// Whether every call of the owner in `test` passes, for the site's
/// parameter, `Cls(<value>)` written in the call or bound once to a local,
/// where `Cls` stores that argument in `attribute` and the value is a literal
/// or a parametrize argument of the test.
fn builds_every_object(
    owner: &PythonOwner,
    owner_source: &str,
    site: &Site,
    attribute: &str,
    test: &PythonTest,
) -> bool {
    let bound = owner
        .parameters
        .iter()
        .filter(|parameter| !matches!(parameter.name.as_str(), "self" | "cls"))
        .position(|parameter| parameter.name == site.parameter);
    let source = dedent(&test.body_text);
    let (Some(index), Ok(Mod::Module(module))) =
        (bound, parse_module_result(Path::new("test.py"), &source))
    else {
        return false;
    };
    let mut locals: Vec<(String, Expr)> = Vec::new();
    visit_statements(&module.body, &mut |stmt| {
        if let Stmt::Assign(assign) = stmt
            && let [Expr::Name(target)] = assign.targets.as_slice()
        {
            locals.push((target.id.to_string(), assign.value.as_ref().clone()));
        }
    });
    let mut calls = 0usize;
    let mut built = 0usize;
    visit_exprs_in_statements(&module.body, &mut |expr| {
        let Expr::Call(call) = expr else {
            return;
        };
        let called = match call.func.as_ref() {
            Expr::Name(name) => name.id.as_str(),
            Expr::Attribute(attribute) => attribute.attr.as_str(),
            _ => return,
        };
        if called != owner.name {
            return;
        }
        calls += 1;
        let passed = call.args.get(index).or_else(|| {
            call.keywords
                .iter()
                .find(|keyword| keyword.arg.as_deref() == Some(site.parameter.as_str()))
                .map(|keyword| &keyword.value)
        });
        let object = match passed {
            Some(Expr::Name(name)) => {
                let mut stores = locals.iter().filter(|(local, _)| local == name.id.as_str());
                match (stores.next(), stores.next()) {
                    (Some((_, value)), None) => value,
                    _ => return,
                }
            }
            Some(object) => object,
            None => return,
        };
        if let Expr::Call(construction) = object
            && let Expr::Name(class) = construction.func.as_ref()
            && let Some(parameter) =
                class_constructor_parameter(owner, owner_source, class.id.as_str(), attribute)
            && let Some(value) = parameter.argument(construction)
            && (matches!(value, Expr::Constant(_))
                || matches!(value, Expr::Name(name)
                    if test.direct_parametrized.iter().any(|direct| direct == name.id.as_str())))
        {
            built += 1;
        }
    });
    calls > 0 && calls == built
}
