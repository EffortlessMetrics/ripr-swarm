//! `==` swapped for `is`, or `!=` for `is not` (#20843).
//!
//! `if level == "build":` to `if level is "build":` gives another answer only
//! for a value that equals `"build"` and is another object. A test that calls
//! `truncate("build")` passes the very object the module compares with, since
//! CPython keeps one copy of a name-like literal, so it passes on both
//! versions.
//!
//! The reader answers only when every swapped comparison has an operand for
//! which "equal" and "the same object" agree on the values the tests show:
//!
//! - a builtin type (`kind == int`), against `type(value)` or a parameter that
//!   every strong call binds to a builtin type. Any other value may bring its
//!   own `==`: `numpy.dtype("float64") == float` holds;
//! - a sentinel bound to `object()`, or a member of an `Enum` of the owner's
//!   file, whichever value it meets;
//! - a flag unpacked from `range(<n>)`, `A, B, C = range(3)`;
//! - a string of at most one Latin-1 character, which CPython shares when it is
//!   read from another string (`text[0]`, `text.split(":")[0]`, `chr(97)`), but
//!   not when `text.lower()`, `str(5)` or an f-string builds it (#21963).
//!   `str(text)`, `format(text)` and `f"{text}"` hand a string back as it is,
//!   and so may `text.replace(..)`;
//! - an element of a parameter that every strong call binds to a display of
//!   literals, `f(["y"])`;
//! - a name-like string, a string of at most one Latin-1 character or a small
//!   int, against a parameter that every strong call binds to a literal of its
//!   own.
//!
//! What the tests pass is known only when every path to the owner is a direct
//! call of a test, or a function that hands its own parameter on:
//! `g("BUILD")` may reach it as `f(text.lower())` (#21963).
//!
//! Anything else keeps the reading it had: two plain names, a longer computed
//! string, `LIMIT = 1000`, an `IntEnum`, a list display. So does a string or
//! number when the run may turn the `SyntaxWarning` of `x is "text"` into an
//! error, because then every test fails on the new code.
//!
//! Static evidence only: this compares source text, it does not run the test.

use super::super::bool_oracle::count_bindings;
use super::super::expr_full_name;
use super::super::module_constants::{
    ModuleBindingFacts, visit_exprs_in_statements, visit_statements,
};
use super::super::owner_method_result::owner_function_body;
use super::super::related_tests::builtin_is_shadowed;
use super::super::sink_alignment::dedent_python;
use super::super::source_facts::parse_module_result;
use super::super::source_utils::{SourceText, line_for_range_start};
use super::{
    BoundaryActivation, CallRow, OwnerKind, PythonAssertionFocus, PythonBoundaryEvidence,
    PythonOwner, PythonRelatedCandidate, literal_value, python_string_literal_value,
    strong_owner_call_rows_with_gaps, unrebound_constants,
};
use rustpython_parser::ast::{self, Constant, Expr, Mod, Stmt};
use rustpython_parser::{Mode, Tok, lexer::lex};
use std::collections::HashMap;

type Token = (Tok, String);

/// Builtin classes, which equal no other class.
const BUILTIN_TYPES: [&str; 12] = [
    "bool",
    "bytes",
    "complex",
    "dict",
    "float",
    "frozenset",
    "int",
    "list",
    "object",
    "set",
    "str",
    "tuple",
];

/// String methods that build a new object even for one character.
/// `"y:1".split(":")[0]`, `chr(121)` and `" y ".strip()` give the shared one.
const BUILDING_METHODS: [&str; 6] = [
    "capitalize",
    "casefold",
    "lower",
    "swapcase",
    "title",
    "upper",
];

/// Builtins that return a string argument itself and build a new string only
/// from something else.
const COPYING_FUNCTIONS: [&str; 2] = ["format", "str"];

/// Evidence that no strong related call can tell the two spellings apart.
/// `only_direct_calls` answers whether no other path reaches the owner.
pub(in crate::analysis::language::python) fn same_object_gap(
    (line, new, old): (usize, &str, &str),
    owner: &PythonOwner,
    source: &str,
    candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    only_direct_calls: impl Fn() -> bool,
) -> Option<PythonBoundaryEvidence> {
    let swaps = swapped_comparisons(old, new)?;
    let Ok(Mod::Module(module)) = parse_module_result(&owner.file, source) else {
        return None;
    };
    let text = SourceText::new(source);
    let line_of = |offset| {
        line_for_range_start(
            &text,
            rustpython_parser::text_size::TextRange::empty(offset),
        )
    };
    let scope = Scope {
        owner,
        body: owner_function_body(&module.body, owner, line, &line_of)?,
        module: &module.body,
        facts: ModuleBindingFacts::of(source, &module.body),
    };
    let constants = unrebound_constants(owner, candidates);
    let (rows, gaps) = strong_owner_call_rows_with_gaps(owner, &constants, candidates, focus);
    let inputs = Inputs {
        rows: if gaps
            || rows.is_empty()
            || !(only_direct_calls() || scope.handed_on_unchanged(candidates))
        {
            &[]
        } else {
            &rows
        },
        candidates,
        warning_may_fail: candidates
            .iter()
            .any(|candidate| candidate.test.warning_may_fail),
    };
    let alike = |swap: &Swap| {
        scope.same_object(&swap.right, &swap.left, &inputs)
            || scope.same_object(&swap.left, &swap.right, &inputs)
    };
    if !swaps.iter().all(alike) {
        return None;
    }
    let first = swaps.first()?;
    let spelled = |operand: &Option<Operand>| match operand {
        Some(Operand::Name(name)) => name.clone(),
        Some(Operand::Literal(value)) => value.clone(),
        Some(Operand::TypeOf) => "type(...)".to_string(),
        Some(Operand::PartOf(_) | Operand::Built | Operand::Copied(_)) | None => {
            "the other operand".to_string()
        }
    };
    Some(PythonBoundaryEvidence {
        activation: BoundaryActivation::Missing,
        discriminator: None,
        observed_calls: Default::default(),
        observed_values: Vec::new(),
        reason: format!(
            "`==` and `is` between `{}` and `{}` differ only for two objects that are equal but not the same, and no strong related call shows such a value",
            spelled(&first.left),
            spelled(&first.right)
        ),
    })
}

/// One side of a swapped comparison the reader can name; anything else (a
/// call, arithmetic) is `None`.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Operand {
    /// A dotted name.
    Name(String),
    /// A string or int literal, as spelled.
    Literal(String),
    /// `type(value)`.
    TypeOf,
    /// `name[...]`, a subscript or slice of a plain name.
    PartOf(String),
    /// A call or f-string that always builds a new string: `name.lower()`,
    /// `f"{name}-1"`.
    Built,
    /// `str(name)`, `format(name)` or `f"{name}"`: new text for a number, and
    /// `name` itself for a string. `None` for an argument that is no name.
    Copied(Option<String>),
}

struct Swap {
    left: Option<Operand>,
    right: Option<Operand>,
}

/// The comparisons of the changed line whose operator moved between equality
/// and identity, when that is the whole edit.
fn swapped_comparisons(old: &str, new: &str) -> Option<Vec<Swap>> {
    let indent = |line: &str| line.len() - line.trim_start().len();
    if old.get(..indent(old)) != new.get(..indent(new)) {
        return None;
    }
    let (old, new) = (tokens(old), tokens(new));
    let (mut at_old, mut at_new) = (0, 0);
    let mut swaps = Vec::new();
    while at_old < old.len() || at_new < new.len() {
        let (was, was_width) = operator(&old[at_old..]);
        let (is, is_width) = operator(&new[at_new..]);
        if let (Some(was), Some(is)) = (was, is)
            && was != is
        {
            // `==` to `is` and `!=` to `is not`; `==` to `!=` is another edit.
            if was.negated != is.negated {
                return None;
            }
            swaps.push(Swap {
                left: operand_before(&new[..at_new]),
                right: operand_after(&new[at_new + is_width..]),
            });
            at_old += was_width;
            at_new += is_width;
            continue;
        }
        if old.get(at_old)? != new.get(at_new)? {
            return None;
        }
        at_old += 1;
        at_new += 1;
    }
    (!swaps.is_empty()).then_some(swaps)
}

/// The tokens of one physical line. A bracket left open for the next line
/// ends the lexer with an error after the last token, which is no loss here.
fn tokens(line: &str) -> Vec<Token> {
    let text = line.trim();
    lex(text, Mode::Module)
        .map_while(Result::ok)
        .filter(|(tok, _)| !matches!(tok, Tok::Newline | Tok::EndOfFile))
        .map(|(tok, range)| {
            let spelled = text
                .get(usize::from(range.start())..usize::from(range.end()))
                .unwrap_or_default();
            (tok, spelled.to_string())
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Operator {
    identity: bool,
    negated: bool,
}

/// The equality or identity operator `tokens` starts with, and its width.
fn operator(tokens: &[Token]) -> (Option<Operator>, usize) {
    let read = |identity, negated| Some(Operator { identity, negated });
    match tokens {
        [(Tok::EqEqual, _), ..] => (read(false, false), 1),
        [(Tok::NotEqual, _), ..] => (read(false, true), 1),
        [(Tok::Is, _), (Tok::Not, _), ..] => (read(true, true), 2),
        [(Tok::Is, _), ..] => (read(true, false), 1),
        _ => (None, 0),
    }
}

/// Whether `tok` can stand beside a whole comparison without joining its
/// operand: `a + b == c` compares a sum, not `b`.
fn ends_comparison(tok: &Tok) -> bool {
    matches!(
        tok,
        Tok::And
            | Tok::Or
            | Tok::Not
            | Tok::If
            | Tok::Elif
            | Tok::Else
            | Tok::While
            | Tok::Return
            | Tok::Assert
            | Tok::Equal
            | Tok::Comma
            | Tok::Colon
            | Tok::Lpar
            | Tok::Rpar
    )
}

/// The positions of the tokens that can end a comparison. One inside a
/// subscript (the colon of `text[1:]`) belongs to its operand.
fn comparison_ends(tokens: &[Token]) -> Vec<usize> {
    let mut open: Vec<usize> = Vec::new();
    let mut ends: Vec<usize> = Vec::new();
    for (at, (tok, _)) in tokens.iter().enumerate() {
        match tok {
            Tok::Lsqb => open.push(ends.len()),
            Tok::Rsqb => {
                if let Some(before) = open.pop() {
                    ends.truncate(before);
                }
            }
            tok if ends_comparison(tok) => ends.push(at),
            _ => {}
        }
    }
    ends
}

fn operand_after(tokens: &[Token]) -> Option<Operand> {
    let end = comparison_ends(tokens)
        .first()
        .copied()
        .unwrap_or(tokens.len());
    // `value == kind(x)`: the bracket belongs to the operand.
    if matches!(tokens.get(end), Some((Tok::Lpar, _))) {
        let close = end + closing(&tokens[end..])?;
        let whole = tokens
            .get(close + 1)
            .is_none_or(|(tok, _)| ends_comparison(tok) && !matches!(tok, Tok::Lpar));
        return whole
            .then(|| called(&tokens[..end], &tokens[end + 1..close]))
            .flatten();
    }
    operand(&tokens[..end])
}

fn operand_before(tokens: &[Token]) -> Option<Operand> {
    let start = comparison_ends(tokens).last().map_or(0, |at| at + 1);
    if start > 0 && matches!(tokens[start - 1].0, Tok::Rpar) {
        let open = (0..start).rev().find(|open| {
            matches!(tokens[*open].0, Tok::Lpar)
                && closing(&tokens[*open..]) == Some(start - 1 - open)
        })?;
        let head = &tokens[..open];
        let from = head
            .iter()
            .rposition(|(tok, _)| ends_comparison(tok))
            .map_or(0, |at| at + 1);
        return (start == tokens.len())
            .then(|| called(&head[from..], &tokens[open + 1..start - 1]))
            .flatten();
    }
    operand(&tokens[start..])
}

/// The index of the bracket that closes the one `tokens` starts with.
fn closing(tokens: &[Token]) -> Option<usize> {
    let mut depth = 0usize;
    tokens.iter().position(|(tok, _)| {
        match tok {
            Tok::Lpar | Tok::Lsqb => depth += 1,
            Tok::Rpar | Tok::Rsqb => depth = depth.saturating_sub(1),
            _ => {}
        }
        depth == 0
    })
}

/// The operand a call of the callee `tokens` with `arguments` gives.
fn called(tokens: &[Token], arguments: &[Token]) -> Option<Operand> {
    match tokens {
        [(Tok::Name { .. }, name)] if name == "type" => Some(Operand::TypeOf),
        [(Tok::Name { .. }, name)] if name == "repr" => Some(Operand::Built),
        [(Tok::Name { .. }, name)] if COPYING_FUNCTIONS.contains(&name.as_str()) => {
            let copied = match arguments {
                [(Tok::Name { .. }, argument)] => Some(argument.clone()),
                _ => None,
            };
            Some(Operand::Copied(copied))
        }
        [.., (Tok::Dot, _), (Tok::Name { .. }, method)]
            if BUILDING_METHODS.contains(&method.as_str()) =>
        {
            Some(Operand::Built)
        }
        _ => None,
    }
}

fn operand(tokens: &[Token]) -> Option<Operand> {
    match tokens {
        [(Tok::String { .. }, value)] if value.starts_with(['f', 'F']) => {
            Some(match only_replacement_field(value) {
                Some(field) => Operand::Copied(leading_name(field)),
                None => Operand::Built,
            })
        }
        [(Tok::String { .. } | Tok::Int { .. }, value)] => Some(Operand::Literal(value.clone())),
        [(Tok::Minus, _), (Tok::Int { .. }, value)] => Some(Operand::Literal(format!("-{value}"))),
        [(Tok::Name { .. }, name), part @ ..]
            if matches!(part, [(Tok::Lsqb, _), ..]) && closing(part) == Some(part.len() - 1) =>
        {
            Some(Operand::PartOf(name.clone()))
        }
        [(Tok::Name { .. }, first), rest @ ..] => {
            let mut name = first.clone();
            for pair in rest.chunks(2) {
                let [(Tok::Dot, _), (Tok::Name { .. }, part)] = pair else {
                    return None;
                };
                name.push('.');
                name.push_str(part);
            }
            Some(Operand::Name(name))
        }
        _ => None,
    }
}

/// `{name}` of `f"{name}"`: the one field of an f-string without other text.
fn only_replacement_field(spelled: &str) -> Option<&str> {
    let field = spelled
        .trim_start_matches(['f', 'F'])
        .trim_matches(['"', '\''])
        .strip_prefix('{')?
        .strip_suffix('}')?;
    (!field.contains(['{', '}'])).then_some(field)
}

/// `name` of `name`, `name!s` or `name:>3`.
fn leading_name(field: &str) -> Option<String> {
    let end = field.find(['!', ':']).unwrap_or(field.len());
    let name = field.get(..end)?.trim();
    (!name.is_empty() && name.chars().all(|ch| ch.is_alphanumeric() || ch == '_'))
        .then(|| name.to_string())
}

/// What the strong related calls pass the owner.
struct Inputs<'a> {
    /// Empty when a call could not be read, or a test may reach the owner
    /// another way.
    rows: &'a [CallRow],
    candidates: &'a [PythonRelatedCandidate<'a>],
    /// A run that turns warnings into failures sees `x is "text"`.
    warning_may_fail: bool,
}

struct Scope<'a> {
    owner: &'a PythonOwner,
    body: &'a [Stmt],
    module: &'a [Stmt],
    facts: ModuleBindingFacts,
}

impl Scope<'_> {
    /// Whether every value the tests show that equals `fixed` is the same
    /// object as `fixed`, when `other` holds that value.
    fn same_object(
        &self,
        fixed: &Option<Operand>,
        other: &Option<Operand>,
        inputs: &Inputs<'_>,
    ) -> bool {
        match fixed {
            Some(Operand::Literal(value)) => {
                !inputs.warning_may_fail
                    && (one_character(value) || cached_literal(value))
                    && (empty_text(value)
                        || self.reads_literals(other, inputs)
                        || self.reads_shared_part(value, other, inputs)
                        || one_character(value) && self.shares_a_character(other, inputs))
            }
            Some(Operand::Name(name)) if self.unpacked_from_range(name) => {
                // A caller may hand in `1.0`, which equals the flag.
                !matches!(other, Some(Operand::Name(read)) if self.is_parameter(read))
                    || self.reads_literals(other, inputs)
            }
            Some(Operand::Name(name)) if self.builtin_type(name) => match other {
                Some(Operand::TypeOf) => self.free_name("type"),
                Some(Operand::Name(read)) => self.reads_builtin_types(read, inputs),
                _ => false,
            },
            Some(Operand::Name(name)) => self.compares_by_identity(name),
            Some(Operand::TypeOf | Operand::PartOf(_) | Operand::Built | Operand::Copied(_))
            | None => false,
        }
    }

    /// Whether `other` is an unrebound parameter that every strong call binds
    /// to a literal whose equal copies are one object.
    fn reads_literals(&self, other: &Option<Operand>, inputs: &Inputs<'_>) -> bool {
        let Some(Operand::Name(name)) = other else {
            return false;
        };
        self.owner.term_facts.is_stable_parameter(name)
            && !inputs.rows.is_empty()
            && inputs.rows.iter().all(|row| {
                row.bindings.get(name).is_some_and(|binding| {
                    binding.value == "None"
                        || python_string_literal_value(&binding.value).is_some()
                        || small_int(&binding.value)
                })
            })
    }

    /// Whether `other` is a subscript or slice of an unrebound parameter that
    /// gives `value` itself for every strong call: a character of a string
    /// literal, or an element of a display that holds only literals.
    fn reads_shared_part(&self, value: &str, other: &Option<Operand>, inputs: &Inputs<'_>) -> bool {
        let Some(Operand::PartOf(name)) = other else {
            return false;
        };
        let of_text = |row: &CallRow| {
            row.bindings
                .get(name)
                .is_some_and(|binding| python_string_literal_value(&binding.value).is_some())
        };
        self.owner.term_facts.is_stable_parameter(name)
            && !inputs.rows.is_empty()
            && (one_character(value) && inputs.rows.iter().all(of_text)
                || self.every_argument(name, inputs, &mut |argument| {
                    is_display_of_literals(argument)
                        || one_character(value)
                            && matches!(argument, Expr::Constant(text) if matches!(text.value, Constant::Str(_)))
                }))
    }

    /// Whether `other` gives the shared object for one character whatever the
    /// tests pass. A parameter gives what they pass, and `text.lower()` or a
    /// local bound to it is new.
    fn shares_a_character(&self, other: &Option<Operand>, inputs: &Inputs<'_>) -> bool {
        match other {
            Some(Operand::Built) => false,
            Some(Operand::Copied(name)) => !self.copies_a_number(name.as_deref(), inputs),
            Some(Operand::PartOf(name)) => !self.owner.term_facts.is_stable_parameter(name),
            Some(Operand::Name(name)) => {
                !self.owner.term_facts.is_stable_parameter(name)
                    && !self.binds_new_text(name, inputs)
            }
            Some(Operand::TypeOf | Operand::Literal(_)) | None => true,
        }
    }

    /// Whether every strong call binds the parameter `name` to a number, from
    /// which `str(name)` builds a new string.
    fn copies_a_number(&self, name: Option<&str>, inputs: &Inputs<'_>) -> bool {
        name.is_some_and(|name| {
            self.owner.term_facts.is_stable_parameter(name)
                && !inputs.rows.is_empty()
                && inputs.rows.iter().all(|row| {
                    row.bindings.get(name).is_some_and(|binding| {
                        binding
                            .value
                            .trim_start_matches('-')
                            .starts_with(|ch: char| ch.is_ascii_digit())
                    })
                })
        })
    }

    /// Whether `value` is itself a call or f-string that builds a new string.
    fn builds_text(&self, value: &Expr, inputs: &Inputs<'_>) -> bool {
        let copies_a_number = |argument: &Expr| match argument {
            Expr::Name(read) => self.copies_a_number(Some(read.id.as_str()), inputs),
            _ => false,
        };
        match value {
            Expr::JoinedStr(text) => match text.values.as_slice() {
                [Expr::FormattedValue(only)] => copies_a_number(&only.value),
                _ => true,
            },
            Expr::Call(call) => match call.func.as_ref() {
                Expr::Name(name) if name.id.as_str() == "repr" => true,
                Expr::Name(name) if COPYING_FUNCTIONS.contains(&name.id.as_str()) => {
                    matches!(call.args.as_slice(), [only] if copies_a_number(only))
                }
                Expr::Attribute(method) => BUILDING_METHODS.contains(&method.attr.as_str()),
                _ => false,
            },
            _ => false,
        }
    }

    /// `name = text.lower()` anywhere in the owner.
    fn binds_new_text(&self, name: &str, inputs: &Inputs<'_>) -> bool {
        let mut found = false;
        visit_statements(self.body, &mut |stmt| {
            if let Stmt::Assign(assign) = stmt {
                found |= self.builds_text(&assign.value, inputs)
                    && assign.targets.iter().any(
                        |target| matches!(target, Expr::Name(target) if target.id.as_str() == name),
                    );
            }
        });
        found
    }

    /// Whether the only other way to the owner is a function of its module
    /// that hands its own parameters on, `def h(t): return f(t)`, and every
    /// test passes that function literals.
    fn handed_on_unchanged(&self, candidates: &[PythonRelatedCandidate<'_>]) -> bool {
        if !matches!(self.owner.owner_kind, Some(OwnerKind::Function)) {
            return false;
        }
        let owner = self.owner.name.as_str();
        let mut through: Vec<&str> = Vec::new();
        for stmt in self.module {
            let hands_on = |function: &ast::StmtFunctionDef| {
                let own = |argument: &Expr| match argument {
                    Expr::Name(read) => {
                        count_bindings(&function.body, read.id.as_str()) == 0
                            && function
                                .args
                                .args
                                .iter()
                                .chain(&function.args.kwonlyargs)
                                .any(|parameter| parameter.def.arg == read.id)
                    }
                    argument => is_shared_literal(argument),
                };
                function.decorator_list.is_empty()
                    && only_calls_with(&function.body, owner, &own) == Some(true)
            };
            match stmt {
                Stmt::FunctionDef(function) if function.name.as_str() == owner => {}
                Stmt::FunctionDef(function) if hands_on(function) => {
                    through.push(function.name.as_str());
                }
                stmt if only_calls_with(std::slice::from_ref(stmt), owner, &|_| false)
                    .is_some() =>
                {
                    return false;
                }
                _ => {}
            }
        }
        let mentioned = |name: &&str| only_calls_with(self.module, name, &|_| false).is_some();
        !through.is_empty()
            && !through.iter().any(mentioned)
            && candidates
                .iter()
                .map(|candidate| candidate.test)
                .all(|test| {
                    let outside = test.constant_rebinding.outside_test_names.as_deref();
                    test.fixture_defs.is_empty()
                        && test.value_helpers.is_empty()
                        && test.imports.iter().all(|import| {
                            import.source_module.is_empty() || import.alias == import.imported
                        })
                        && outside.is_some_and(|names| {
                            !names
                                .iter()
                                .any(|name| name == owner || through.contains(&name.as_str()))
                        })
                        && parse_module_result(&test.file, &dedent_python(&test.body_text))
                            .is_ok_and(|parsed| {
                                let Mod::Module(body) = parsed else {
                                    return false;
                                };
                                through.iter().all(|name| {
                                    only_calls_with(&body.body, name, &is_shared_literal)
                                        != Some(false)
                                })
                            })
                })
    }

    fn free_name(&self, name: &str) -> bool {
        !self.bound_in_owner(name) && self.facts.unbound(name)
    }

    fn builtin_type(&self, name: &str) -> bool {
        BUILTIN_TYPES.contains(&name) && self.free_name(name)
    }

    /// Whether `name` is an unrebound parameter for which every strong call
    /// spells a builtin type, `f(int)`.
    fn reads_builtin_types(&self, name: &str, inputs: &Inputs<'_>) -> bool {
        // One answer a type, not one a call: each asks every related test
        // (#21963).
        let mut shadowed: HashMap<&str, bool> = HashMap::new();
        self.every_argument(name, inputs, &mut |argument| {
            let Expr::Name(read) = argument else {
                return false;
            };
            let Some(builtin) = BUILTIN_TYPES
                .into_iter()
                .find(|builtin| *builtin == read.id.as_str())
            else {
                return false;
            };
            !*shadowed.entry(builtin).or_insert_with(|| {
                inputs
                    .candidates
                    .iter()
                    .any(|candidate| builtin_is_shadowed(candidate.test, builtin))
            })
        })
    }

    /// Whether `name` is an unrebound parameter and `accepts` holds for the
    /// argument every strong call spells for it.
    fn every_argument(
        &self,
        name: &str,
        inputs: &Inputs<'_>,
        accepts: &mut dyn FnMut(&Expr) -> bool,
    ) -> bool {
        let skip = usize::from(!matches!(self.owner.owner_kind, Some(OwnerKind::Function)));
        let Some(position) = self
            .owner
            .parameters
            .iter()
            .position(|parameter| parameter.name == name)
            .and_then(|at| at.checked_sub(skip))
        else {
            return false;
        };
        self.owner.term_facts.is_stable_parameter(name)
            && !inputs.rows.is_empty()
            && inputs.rows.iter().all(|row| {
                let Ok(Mod::Module(line)) = parse_module_result(&row.file, row.text.trim()) else {
                    return false;
                };
                let (mut calls, mut types) = (0, 0);
                visit_exprs_in_statements(&line.body, &mut |part| {
                    if let Expr::Call(call) = part
                        && expr_full_name(&call.func).is_some_and(|callee| {
                            callee.rsplit('.').next() == Some(self.owner.name.as_str())
                        })
                    {
                        calls += 1;
                        let named = call.keywords.iter().find(|keyword| {
                            keyword.arg.as_ref().is_some_and(|arg| arg.as_str() == name)
                        });
                        let argument = named.map(|keyword| &keyword.value);
                        types += usize::from(
                            argument
                                .or_else(|| call.args.get(position))
                                .is_some_and(&mut *accepts),
                        );
                    }
                });
                calls > 0 && calls == types
            })
    }

    /// Whether equality with the value `name` holds is identity.
    fn compares_by_identity(&self, name: &str) -> bool {
        let mut name = name.to_string();
        // `YEARS = Unit.YEARS` in the owner's body.
        if self.bound_in_owner(&name) {
            let mut sources = self.body.iter().filter_map(|stmt| match stmt {
                Stmt::Assign(assign) => match assign.targets.as_slice() {
                    [Expr::Name(target)] if target.id.as_str() == name => {
                        expr_full_name(&assign.value)
                    }
                    _ => None,
                },
                _ => None,
            });
            let (Some(source), None) = (sources.next(), sources.next()) else {
                return false;
            };
            if count_bindings(self.body, &name) != 1 || self.is_parameter(&name) {
                return false;
            }
            name = source;
        }
        match name.split_once('.') {
            None if self.bound_in_owner(&name) => false,
            None => self.facts.bound_once(&name) && binds_new_object(self.module, &name),
            Some((base, member)) if !member.contains('.') => {
                if self.facts.may_assign_attribute(member) {
                    return false;
                }
                if matches!(base, "self" | "cls") {
                    return self
                        .class_body(&self.owner.class_path)
                        .is_some_and(|body| binds_new_object(body, member));
                }
                !self.bound_in_owner(base)
                    && self.facts.bound_once(base)
                    && self.enum_member(base, member)
            }
            Some(_) => false,
        }
    }

    fn is_parameter(&self, name: &str) -> bool {
        self.owner
            .parameters
            .iter()
            .any(|parameter| parameter.name == name)
    }

    fn bound_in_owner(&self, name: &str) -> bool {
        self.is_parameter(name) || count_bindings(self.body, name) > 0
    }

    fn class_body(&self, name: &str) -> Option<&[Stmt]> {
        self.module.iter().find_map(|stmt| match stmt {
            Stmt::ClassDef(class) if class.name.as_str() == name => Some(class.body.as_slice()),
            _ => None,
        })
    }

    /// Whether `name` is one of the flags of `A, B, C = range(3)`.
    fn unpacked_from_range(&self, name: &str) -> bool {
        !self.bound_in_owner(name)
            && self.facts.bound_once(name)
            && self.module.iter().any(|stmt| {
                let Stmt::Assign(assign) = stmt else {
                    return false;
                };
                let ([Expr::Tuple(targets)], Expr::Call(call)) =
                    (assign.targets.as_slice(), assign.value.as_ref())
                else {
                    return false;
                };
                targets
                    .elts
                    .iter()
                    .all(|target| matches!(target, Expr::Name(_)))
                    && targets
                        .elts
                        .iter()
                        .any(|target| matches!(target, Expr::Name(id) if id.id.as_str() == name))
                    && self.facts.unbound("range")
                    && expr_full_name(&call.func).as_deref() == Some("range")
                    && call.keywords.is_empty()
                    && matches!(call.args.as_slice(), [Expr::Constant(count)]
                        if matches!(&count.value, Constant::Int(_)))
                    && targets.elts.len() <= 256
            })
    }

    /// Whether `class.member` is a member of a plain `enum.Enum` of this file
    /// that keeps the generated equality.
    fn enum_member(&self, class: &str, member: &str) -> bool {
        self.module.iter().any(|stmt| {
            let Stmt::ClassDef(definition) = stmt else {
                return false;
            };
            definition.name.as_str() == class
                && definition.keywords.is_empty()
                && definition.decorator_list.is_empty()
                && matches!(definition.bases.as_slice(), [base]
                    if matches!(expr_full_name(base).as_deref(), Some("Enum"))
                        && self.imports_enum())
                && definition.body.iter().all(|stmt| {
                    !matches!(stmt, Stmt::FunctionDef(function)
                        if function.name.as_str() == "__eq__")
                })
                && definition.body.iter().any(|stmt| {
                    matches!(stmt, Stmt::Assign(assign)
                        if matches!(assign.targets.as_slice(), [Expr::Name(target)]
                            if target.id.as_str() == member))
                })
        })
    }

    fn imports_enum(&self) -> bool {
        self.facts.bound_once("Enum")
            && self.module.iter().any(|stmt| {
                matches!(stmt, Stmt::ImportFrom(import)
                if import.module.as_ref().is_some_and(|module| module.as_str() == "enum")
                    && import.names.iter().any(|name| {
                        name.name.as_str() == "Enum" && name.asname.is_none()
                    }))
            })
    }
}

/// Whether every mention of the function `name` in `body` is a call whose
/// arguments all pass `accepts`. `None` when `body` does not mention it.
fn only_calls_with(body: &[Stmt], name: &str, accepts: &impl Fn(&Expr) -> bool) -> Option<bool> {
    let names_it = |part: &Expr| match part {
        Expr::Name(read) => read.id.as_str() == name,
        Expr::Attribute(read) => read.attr.as_str() == name,
        _ => false,
    };
    let (mut mentions, mut calls) = (0, 0);
    visit_exprs_in_statements(body, &mut |part| {
        mentions += usize::from(names_it(part));
        if let Expr::Call(call) = part
            && names_it(&call.func)
            && call.args.iter().all(accepts)
            && call
                .keywords
                .iter()
                .all(|keyword| keyword.arg.is_some() && accepts(&keyword.value))
        {
            calls += 1;
        }
    });
    (mentions > 0).then_some(mentions == calls)
}

/// A literal whose equal copies are one object.
fn is_shared_literal(argument: &Expr) -> bool {
    let Expr::Constant(constant) = argument else {
        return false;
    };
    match &constant.value {
        Constant::None | Constant::Bool(_) => true,
        Constant::Str(text) => {
            text.chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
                || (text.chars().count() == 1 && text.chars().all(|ch| u32::from(ch) < 256))
        }
        Constant::Int(number) => number
            .to_string()
            .parse::<i64>()
            .is_ok_and(|number| (-5..=256).contains(&number)),
        _ => false,
    }
}

/// `["y", "n"]`, `("y",)` or `{"k": "y"}`.
fn is_display_of_literals(argument: &Expr) -> bool {
    match argument {
        Expr::List(list) => list.elts.iter().all(is_shared_literal),
        Expr::Tuple(tuple) => tuple.elts.iter().all(is_shared_literal),
        Expr::Dict(dict) => {
            dict.keys.iter().all(Option::is_some) && dict.values.iter().all(is_shared_literal)
        }
        _ => false,
    }
}

/// `name = object()` as the only binding of `name` in `body`.
fn binds_new_object(body: &[Stmt], name: &str) -> bool {
    count_bindings(body, name) == 1
        && body.iter().any(|stmt| {
            matches!(stmt, Stmt::Assign(assign)
                if matches!(assign.targets.as_slice(), [Expr::Name(target)]
                    if target.id.as_str() == name)
                    && matches!(assign.value.as_ref(), Expr::Call(call)
                        if call.args.is_empty()
                            && call.keywords.is_empty()
                            && expr_full_name(&call.func).as_deref() == Some("object")))
        })
}

/// `""`, of which CPython keeps one copy however it is made.
fn empty_text(literal: &str) -> bool {
    literal.starts_with(['"', '\''])
        && python_string_literal_value(literal).is_some_and(|text| text.is_empty())
}

/// A plain string of at most one Latin-1 character.
fn one_character(literal: &str) -> bool {
    if !literal.starts_with(['"', '\'']) {
        return false;
    }
    python_string_literal_value(literal).is_some_and(|text| {
        let mut characters = text.chars();
        match (characters.next(), characters.next(), characters.next()) {
            (None, ..) => true,
            (Some(only), None, _) => only != '\\' && u32::from(only) < 256,
            // One escape, `"\n"`.
            (Some('\\'), Some(kind), None) => matches!(kind, 'n' | 't' | 'r' | '\\' | '\'' | '"'),
            _ => false,
        }
    })
}

/// A literal whose equal copies in the tests are one object: a name-like
/// string, or an int CPython preallocates.
fn cached_literal(literal: &str) -> bool {
    small_int(literal)
        || (literal.starts_with(['"', '\''])
            && python_string_literal_value(literal).is_some_and(|text| {
                text.chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            }))
}

fn small_int(literal: &str) -> bool {
    literal_value(literal)
        .and_then(|value| value.parse::<i64>().ok())
        .is_some_and(|value| (-5..=256).contains(&value))
}

#[cfg(test)]
mod tests;
