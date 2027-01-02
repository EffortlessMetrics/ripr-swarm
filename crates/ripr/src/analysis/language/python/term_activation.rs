//! Removed-term activation evidence for the Python preview adapter (#6733).
//!
//! A change that removes (or adds) one additive call term
//! (`total + shipping_fee(subtotal_cents)` -> `total`) changes the owner's
//! result only for inputs where that term is nonzero. A strong exact-value
//! assertion whose every call gives the term the value `0` passes before and
//! after the change, so reach plus a strong oracle does not discriminate it.
//!
//! The rule reads one call deep, and only one callee shape: a same-file
//! module function whose body is a single guarded return,
//!
//! ```python
//! def shipping_fee(subtotal_cents):
//!     if subtotal_cents >= FREE_SHIPPING_CENTS:
//!         return 0
//!     return FLAT_SHIPPING_CENTS
//! ```
//!
//! where the guard compares one parameter with a literal or an unrebound
//! module constant and both returns are literals or such constants. The
//! callee's guarded parameter must take a value the boundary rule already
//! resolves (`boundary.rs`): a literal argument, or an owner parameter that a
//! strong related call binds to a literal. The term is inactive only when
//! every strong related call a strong assertion observes resolves and every
//! one evaluates the term to `0`. A discarded expression statement whose
//! owner does not store the changed expression is ignored (#7562). Any
//! unresolved call, unclear observation, or no observed call at all, leaves
//! the verdict to the other rules.

use super::assertion_selection::PythonAssertionFocus;
use super::boundary::discarded_call::{joined_statement, makes_assertion};
use super::boundary::{
    CallRow, PythonOwnerCallValues, literal_value, static_operand, strong_owner_call_values,
    unrebound_constants,
};
use super::effect_alignment::ChangedEffect;
use super::module_constants::{body_bound_names, mentions_identifier};
use super::no_behavior::{call_arglists_with_offsets, split_top_level_args};
use super::related_tests::{PythonHiddenCode, PythonRelatedCandidate, python_text_hides_code};
use super::source_utils::{SourceText, line_for_range_end, line_for_range_start, text_for_range};
use super::static_limits::has_identifier_boundary;
use super::{PythonAssertion, PythonOwner, PythonParameter, PythonTest, expr_full_name};
use crate::analysis::language::python::rustpython_substrate::{Mode, parse};
use crate::{
    domain::{OracleStrength, OwnerKind, ValueContext},
    value_origins::LocatedValueFact as ValueFact,
};
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use rustpython_parser::text_size::TextSize;

/// A function body that is one guarded return of literals:
/// `if <parameter> <op> <operand>: return <then>` then `return <else>`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(super) struct PythonGuardedReturn {
    pub(super) parameter: String,
    pub(super) operator: &'static str,
    pub(super) operand: String,
    pub(super) then_value: String,
    pub(super) else_value: String,
}

/// Body facts used by bounded term activation and helper alignment.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct PythonTermFacts {
    /// Conservative raw yield presence, including unresolved string/nested
    /// text. Only helper-derived credit reads this refusal fact.
    may_yield: bool,
    /// As a callee: its one guarded return, when the function is undecorated
    /// and synchronous (a decorator or `async def` changes what a call returns).
    guarded_return: Option<PythonGuardedReturn>,
    /// As a caller: the parameters that hold their call-site value on every
    /// line of the body. Empty when the body has a nested scope, a lambda, a
    /// comprehension or a walrus, or binds names the walk cannot enumerate.
    stable_parameters: Vec<String>,
    /// As a caller: the names its body binds, so a callee name it shadows is
    /// not read as the module function.
    bound_names: Option<Vec<String>>,
    /// The parameter the function hands back: its one `return` is the last
    /// statement, `return <parameter>`, the parameter is never rebound, and
    /// the function is not a generator and has no decorator other than
    /// `@classmethod` or `@staticmethod`, which only bind the call. A caller's
    /// result is then the very object it passed (RIPR-SPEC-0238 rule 17,
    /// #7586, #7634).
    returned_parameter: Option<String>,
    /// The owner's own span calls its own name (`name(`, `self.name(`): the
    /// function may recurse. Textual and over-approximate (#5491 `missing_input`
    /// withholds on it).
    calls_own_name: bool,
    /// The owner can run again inside one call: it calls itself, or a
    /// function of its file that it calls, directly or not, calls it
    /// (`owner_reentry.rs`,
    /// #19548). Found per classification from the file's text and the run's
    /// owners, so it is never stored: a cached fact reads false.
    #[serde(skip)]
    runs_again: bool,
    /// The owner makes no call but a literal's method or an inert builtin
    /// (`module_callees::calls_opaque_attribute`). A call such as
    /// `registry.retry(..)`, `type(cls).retry(..)` or `self.store.retry(..)`
    /// may run project code that calls back into the owner with inputs no
    /// test names, which neither `module_callees` nor `same_class_callees`
    /// records (#19501). False by default and in facts
    /// read from an older cache, so a consumer fails closed.
    #[serde(default)]
    attribute_calls_closed: bool,
    /// The function's text holds no `return` and no `yield` as code, so a
    /// call's result is never a value the body computed (the implicit `None`,
    /// or a coroutine/wrapper the call returns before the body runs). Textual
    /// and over-approximate: a nested or bare `return` makes it false.
    returns_no_value: bool,
    /// The start line of the first top-level body statement that mentions
    /// each parameter as code. A parameter no statement mentions is absent,
    /// and facts read from an older cache carry none.
    #[serde(default)]
    first_mention_lines: Vec<(String, usize)>,
    /// For a nested function whose name the module binds to something that
    /// cannot run it: the module-level names that can (`module_namesake.rs`,
    /// #21882).
    #[serde(default)]
    pub(super) module_namesake_reach: Option<Vec<String>>,
    /// The bare name this function hands its own parameters to: it is
    /// undecorated, synchronous and nothing but `return name(p1, .., pn)`
    /// with every parameter in order, literals aside (#21491, #22645).
    #[serde(default)]
    forwards_to: Option<ForwardedCall>,
    /// The keywords the body asks of its `**kwargs` that no code of the
    /// workspace passes (`unpassed_keyword/callers.rs`, #23186). Found per run,
    /// so it is never stored: a cached fact has none.
    #[serde(skip)]
    unpassed_keywords: Vec<String>,
}

/// The one call a pure forwarder makes (#21491).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct ForwardedCall {
    pub(super) callee: String,
    /// How many leading parameters are passed by position. The rest are passed
    /// by keyword under their own names (`size=size`).
    pub(super) positional: usize,
    /// The literals it adds of its own: `return name(size, 3)` (#22645).
    #[serde(default)]
    pub(super) fixed: Vec<FixedArgument>,
}

/// A literal a pure forwarder passes beside its parameters (#22645).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct FixedArgument {
    /// The keyword, or `None` for a positional argument.
    pub(super) name: Option<String>,
    /// The position, for one without a keyword.
    pub(super) at: usize,
    /// The Python text of the literal.
    pub(super) value: String,
}

/// The text of a number, a bool, `None` or a plain string.
fn literal_text(value: &Expr) -> Option<String> {
    let number = |value: &Expr| match value {
        Expr::Constant(constant) => match &constant.value {
            ast::Constant::Int(number) => Some(number.to_string()),
            ast::Constant::Float(number) if number.is_finite() => Some(format!("{number:?}")),
            _ => None,
        },
        _ => None,
    };
    match value {
        Expr::UnaryOp(unary) if matches!(unary.op, ast::UnaryOp::USub) => {
            number(&unary.operand).map(|number| format!("-{number}"))
        }
        Expr::Constant(constant) => match &constant.value {
            ast::Constant::None => Some("None".to_string()),
            ast::Constant::Bool(true) => Some("True".to_string()),
            ast::Constant::Bool(false) => Some("False".to_string()),
            ast::Constant::Str(text)
                if text.chars().all(|ch| {
                    (ch.is_ascii_graphic() || ch == ' ') && !matches!(ch, '"' | '\\')
                }) =>
            {
                Some(format!("\"{text}\""))
            }
            _ => number(value),
        },
        _ => None,
    }
}

impl PythonTermFacts {
    pub(super) fn unpassed_keywords(&self) -> &[String] {
        &self.unpassed_keywords
    }

    pub(super) fn set_unpassed_keywords(&mut self, keywords: Vec<String>) {
        self.unpassed_keywords = keywords;
    }

    /// The start line of the first top-level body statement that mentions
    /// `name`: before it, the body cannot have changed the object the caller
    /// passed (#16203).
    pub(super) fn first_mention_line(&self, name: &str) -> Option<usize> {
        self.first_mention_lines
            .iter()
            .find(|(parameter, _)| parameter == name)
            .map(|(_, line)| *line)
    }

    pub(super) fn forwards_to(&self) -> Option<&ForwardedCall> {
        self.forwards_to.as_ref()
    }

    pub(super) fn with_forwards_to(mut self, call: Option<ForwardedCall>) -> Self {
        self.forwards_to = call;
        self
    }

    pub(super) fn returns_no_value(&self) -> bool {
        self.returns_no_value
    }

    pub(super) fn calls_own_name(&self) -> bool {
        self.calls_own_name
    }

    pub(super) fn with_calls_own_name(mut self, calls: bool) -> Self {
        self.calls_own_name = calls;
        self
    }

    pub(super) fn with_run_again(mut self) -> Self {
        self.runs_again = true;
        self
    }

    /// The owner can run again inside one test call, by recursion or through
    /// a function of its file, with arguments no test call spells. The
    /// strong test calls are then not every input its changed line sees
    /// (#19548). Narrower than `calls_own_name`, which also counts
    /// `super().name(` and a call on another receiver.
    pub(super) fn runs_beyond_test_calls(&self) -> bool {
        self.runs_again
    }

    pub(super) fn calls_opaque_attribute(&self) -> bool {
        !self.attribute_calls_closed
    }

    pub(super) fn with_calls_opaque_attribute(mut self, calls: bool) -> Self {
        self.attribute_calls_closed = !calls;
        self
    }

    /// Count statement bindings in the parsed body, including repeated names
    /// in compound suites. Parameters are excluded. An opaque scope has no
    /// count, and expression-level bindings still need their own check.
    pub(super) fn body_binding_count(&self, name: &str) -> Option<usize> {
        let bound = self.bound_names.as_ref()?;
        Some(bound.iter().filter(|bound| bound.as_str() == name).count())
    }

    /// Whether the body never rebinds this parameter (and has no scope the
    /// walk cannot read), so a call-site value is the value the body sees.
    pub(super) fn is_stable_parameter(&self, name: &str) -> bool {
        self.stable_parameters.iter().any(|stable| stable == name)
    }

    pub(super) fn may_yield(&self) -> bool {
        self.may_yield
    }

    pub(super) fn returned_parameter(&self) -> Option<&str> {
        self.returned_parameter.as_deref()
    }
}

/// The rule 20 facts of a function owner.
pub(super) fn term_facts(
    source: &SourceText<'_>,
    body: &[Stmt],
    parameters: &[PythonParameter],
    owner_text: &str,
    wrapped: bool,
    // Every decorator is `@classmethod` or `@staticmethod`.
    binding_only: bool,
) -> PythonTermFacts {
    let bound_names = body_bound_names(body);
    // The outer async declaration changes how a caller obtains the return
    // value. It does not rebind a parameter inside the function.
    let async_signature = owner_text.strip_prefix("async");
    let scope_text = async_signature.unwrap_or(owner_text);
    let opaque_scope = ["lambda", "for", "async", "await", ":="]
        .into_iter()
        .any(|keyword| code_mentions(scope_text, keyword));
    let stable_parameters = match (&bound_names, opaque_scope) {
        (Some(bound), false) => parameters
            .iter()
            .map(|parameter| parameter.name.clone())
            .filter(|name| !bound.contains(name))
            .collect(),
        _ => Vec::new(),
    };
    let returned_parameter = match body.last() {
        Some(Stmt::Return(ast::StmtReturn {
            value: Some(value), ..
        })) if binding_only
            && code_mention_count(owner_text, "return") == 1
            && code_mention_count(owner_text, "yield") == 0 =>
        {
            match value.as_ref() {
                Expr::Name(name) if stable_parameters.iter().any(|p| p == name.id.as_str()) => {
                    Some(name.id.to_string())
                }
                _ => None,
            }
        }
        _ => None,
    };
    // The statement texts once: the scan below reads each of them for every
    // parameter. A statement the scan must refuse is found once too, since
    // that reading costs a pass over the statement.
    let statement_texts: Vec<String> = body
        .iter()
        .map(|statement| text_for_range(source, statement.range()))
        .collect();
    let statement_unreadable: Vec<bool> = statement_texts
        .iter()
        .map(|text| code_may_fold_a_name(text) || code_reader_stops_short(text))
        .collect();
    let first_mention_lines = parameters
        .iter()
        .filter_map(|parameter| {
            // #16221: Python NFKC-normalises identifiers, so a raw spelling
            // match can miss a prior use (`K` for `K`). A non-ASCII character
            // in code may spell the parameter under such a normalization or a
            // confusable, so abstain for that parameter; non-ASCII string
            // data or comment text cannot name it.
            if !parameter.name.chars().all(crate::analysis::folds_to_itself) {
                return None;
            }
            let mut first = None;
            for ((statement, text), unreadable) in
                body.iter().zip(&statement_texts).zip(&statement_unreadable)
            {
                // A statement the text reader stops short of hides every
                // later mention in it: reading on would take a later line
                // for the parameter's first mention.
                if *unreadable {
                    return None;
                }
                if code_mentions(text, &parameter.name) {
                    let line = line_for_range_start(source, statement.range());
                    first = Some((parameter.name.clone(), line));
                    break;
                }
            }
            first
        })
        .collect();
    PythonTermFacts {
        may_yield: super::mentions_python_name(owner_text, "yield"),
        guarded_return: (!wrapped)
            .then(|| guarded_return(source, body, parameters))
            .flatten(),
        // Existing call-site propagation only models synchronous callers.
        stable_parameters: if async_signature.is_some() {
            Vec::new()
        } else {
            stable_parameters
        },
        bound_names,
        returned_parameter,
        calls_own_name: false,
        runs_again: false,
        attribute_calls_closed: false,
        returns_no_value: code_mention_count(owner_text, "return") == 0
            && code_mention_count(owner_text, "yield") == 0,
        first_mention_lines,
        module_namesake_reach: None,
        forwards_to: None,
        unpassed_keywords: Vec::new(),
    }
}

/// The call of a body that is one `return name(p1, .., pn)`, a docstring
/// aside, where `p1 .. pn` are all of `args`, plain and without defaults, in
/// order. A parameter may be passed under its own name (`size=size`), and the
/// result may be held in a local first (`out = name(size)`, `return out`).
/// Literals may follow the parameters or stand under a keyword
/// (`name(size, 3)`, `name(size, limit=3)`, #22645).
pub(super) fn forwarded_call(args: &ast::Arguments, body: &[Stmt]) -> Option<ForwardedCall> {
    let plain = args.posonlyargs.is_empty()
        && args.kwonlyargs.is_empty()
        && args.vararg.is_none()
        && args.kwarg.is_none()
        && args.args.iter().all(|arg| arg.default.is_none());
    let body = match body {
        [Stmt::Expr(docstring), rest @ ..]
            if matches!(
                docstring.value.as_ref(),
                Expr::Constant(constant) if matches!(constant.value, ast::Constant::Str(_))
            ) =>
        {
            rest
        }
        body => body,
    };
    let (held, returned) = match body {
        [Stmt::Return(returned)] => (None, returned),
        [Stmt::Assign(held), Stmt::Return(returned)] => (Some(held), returned),
        _ => return None,
    };
    let returned = returned.value.as_deref()?;
    let value = match held {
        None => returned,
        Some(held) => match (held.targets.as_slice(), returned) {
            ([Expr::Name(target)], Expr::Name(returned)) if target.id == returned.id => {
                held.value.as_ref()
            }
            _ => return None,
        },
    };
    let Expr::Call(call) = value else {
        return None;
    };
    let Expr::Name(callee) = call.func.as_ref() else {
        return None;
    };
    let own = |value: &Expr, parameter: &ast::ArgWithDefault| matches!(value, Expr::Name(name) if name.id == parameter.def.arg);
    let handed = call
        .args
        .iter()
        .zip(&args.args)
        .take_while(|(argument, parameter)| own(argument, parameter))
        .count();
    let (positional, named) = args.args.split_at_checked(handed)?;
    let mut fixed = Vec::new();
    for (at, argument) in call.args.iter().enumerate().skip(handed) {
        fixed.push(FixedArgument {
            name: None,
            at,
            value: literal_text(argument)?,
        });
    }
    let own_keyword = |keyword: &ast::Keyword| {
        named.iter().any(|parameter| {
            keyword.arg.as_ref() == Some(&parameter.def.arg) && own(&keyword.value, parameter)
        })
    };
    for keyword in call.keywords.iter().filter(|keyword| !own_keyword(keyword)) {
        fixed.push(FixedArgument {
            name: Some(keyword.arg.as_ref()?.to_string()),
            at: 0,
            value: literal_text(&keyword.value)?,
        });
    }
    let handed_on = named.iter().all(|parameter| {
        call.keywords.iter().any(|keyword| {
            keyword.arg.as_ref() == Some(&parameter.def.arg) && own(&keyword.value, parameter)
        })
    });
    let own_name = args.args.iter().any(|arg| arg.def.arg == callee.id)
        || held.is_some_and(|held| {
            matches!(held.targets.as_slice(), [Expr::Name(target)] if target.id == callee.id)
        });
    (plain && handed_on && !own_name).then(|| ForwardedCall {
        callee: callee.id.to_string(),
        positional: positional.len(),
        fixed,
    })
}

/// Whether `text` holds `token` as code, not in a string, docstring or
/// comment; a word token must stand as a whole identifier.
fn code_mentions(text: &str, token: &str) -> bool {
    code_mention_count(text, token) > 0
}

/// Whether `text` holds a character outside strings and comments that does not
/// fold to itself: it may spell an identifier in code, and Python may
/// normalize it onto another name (`K` is `K`), so a raw-text scan cannot
/// safely read past it (#16221).
fn code_may_fold_a_name(text: &str) -> bool {
    let mut hidden = PythonHiddenCode::new(text);
    text.char_indices()
        .any(|(offset, ch)| !crate::analysis::folds_to_itself(ch) && !hidden.hides(offset))
}

/// Whether `text` holds a single-line f-string whose quote pairing cannot be
/// followed, or a field of a triple-quoted f-string the reader cannot prove
/// closed: after it the reader hides the rest of the text, so a mention of
/// the parameter there is missed. For finding calls a miss withholds; for a
/// first mention it would let the sort gate fire on a body that reaches the
/// list before the sorted line (#16203 review).
fn code_reader_stops_short(text: &str) -> bool {
    PythonHiddenCode::new(text).hides_unproven_rest()
}

/// How many times `text` holds `token` as code (see `code_mentions`).
pub(super) fn code_mention_count(text: &str, token: &str) -> usize {
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    let word = token.chars().all(is_word);
    let mut hidden = PythonHiddenCode::new(text);
    text.match_indices(token)
        .filter(|(start, _)| {
            let (start, end) = (*start, start + token.len());
            let whole = !word
                || (!text[..start].chars().next_back().is_some_and(is_word)
                    && !text[end..].chars().next().is_some_and(is_word));
            whole && !hidden.hides(start)
        })
        .count()
}

/// The guarded-return shape of a function body, when it has exactly that
/// shape (a leading docstring is allowed).
fn guarded_return(
    source: &str,
    body: &[Stmt],
    parameters: &[PythonParameter],
) -> Option<PythonGuardedReturn> {
    let body = match body.first() {
        Some(Stmt::Expr(expr))
            if matches!(
                expr.value.as_ref(),
                Expr::Constant(ast::ExprConstant {
                    value: ast::Constant::Str(_),
                    ..
                })
            ) =>
        {
            &body[1..]
        }
        _ => body,
    };
    let [Stmt::If(guard), Stmt::Return(fallback)] = body else {
        return None;
    };
    let [Stmt::Return(early)] = guard.body.as_slice() else {
        return None;
    };
    if !guard.orelse.is_empty() {
        return None;
    }
    let Expr::Compare(compare) = guard.test.as_ref() else {
        return None;
    };
    let ([operator], [operand]) = (compare.ops.as_slice(), compare.comparators.as_slice()) else {
        return None;
    };
    let Expr::Name(parameter) = compare.left.as_ref() else {
        return None;
    };
    let parameter = parameter.id.to_string();
    if !parameters
        .iter()
        .any(|declared| declared.name == parameter && !declared.keyword_only)
    {
        return None;
    }
    let operator = match operator {
        ast::CmpOp::Lt => "<",
        ast::CmpOp::LtE => "<=",
        ast::CmpOp::Gt => ">",
        ast::CmpOp::GtE => ">=",
        ast::CmpOp::Eq => "==",
        ast::CmpOp::NotEq => "!=",
        _ => return None,
    };
    let value_text = |value: &Option<Box<Expr>>| {
        value
            .as_deref()
            .map(|value| text_for_range(source, value.range()).trim().to_string())
    };
    Some(PythonGuardedReturn {
        parameter,
        operator,
        operand: text_for_range(source, operand.range()).trim().to_string(),
        then_value: value_text(&early.value)?,
        else_value: value_text(&fallback.value)?,
    })
}

/// The one additive call term a change removes or adds.
#[derive(Debug, PartialEq, Eq)]
struct CallTerm<'a> {
    callee: &'a str,
    arguments: Vec<&'a str>,
    text: &'a str,
}

/// The additive call term (`+ f(args)` or `- f(args)`) that is the whole
/// difference between the old and the new line, removed or added. The term
/// must sit where dropping it leaves the rest of the expression intact: after
/// an operand and before a closing bracket, a comma, another additive
/// operator, a comment or the end of the line (`x - f(y) * 2` is not one).
fn changed_call_term<'a>(old_line: &'a str, new_line: &'a str) -> Option<CallTerm<'a>> {
    let prefix: usize = old_line
        .chars()
        .zip(new_line.chars())
        .take_while(|(old, new)| old == new)
        .map(|(ch, _)| ch.len_utf8())
        .sum();
    let (old_rest, new_rest) = (old_line.get(prefix..)?, new_line.get(prefix..)?);
    let suffix: usize = old_rest
        .chars()
        .rev()
        .zip(new_rest.chars().rev())
        .take_while(|(old, new)| old == new)
        .map(|(ch, _)| ch.len_utf8())
        .sum();
    let old_middle = old_rest.get(..old_rest.len().checked_sub(suffix)?)?;
    let new_middle = new_rest.get(..new_rest.len().checked_sub(suffix)?)?;
    let (longer, middle) = match (old_middle.trim().is_empty(), new_middle.trim().is_empty()) {
        (false, true) => (old_line, old_middle),
        (true, false) => (new_line, new_middle),
        _ => return None,
    };
    // A term inside a string or a comment is not live code, and a term in a
    // `def` header sits in a default value, read in the enclosing scope.
    let sign = prefix + (middle.len() - middle.trim_start().len());
    if python_text_hides_code(longer, sign) || longer.trim_start().starts_with("def ") {
        return None;
    }
    let before = longer.get(..prefix)?.trim_end();
    let after = longer.get(prefix + middle.len()..)?.trim_start();
    let last_word = before
        .rsplit(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        .next()
        .unwrap_or_default();
    let operand_ends = before.chars().last().is_some_and(|ch| {
        crate::analysis::is_name_letter(ch) || matches!(ch, '_' | ')' | ']' | '"' | '\'')
    }) && !matches!(
        last_word,
        "return"
            | "yield"
            | "in"
            | "is"
            | "and"
            | "or"
            | "not"
            | "if"
            | "else"
            | "lambda"
            | "await"
            | "raise"
            | "assert"
            | "del"
            | "except"
    );
    // At the end of the line the expression must end too: an open bracket or
    // a `\` continuation can carry a `* 2` on the next line.
    let line_ends_expression =
        bracket_depth(longer) == Some(0) && !longer.trim_end().ends_with('\\');
    let rest_intact = ((after.is_empty() || after.starts_with('#')) && line_ends_expression)
        || after.starts_with([')', ']', '}', ',', '+'])
        || (after.starts_with('-') && !after.starts_with("->"));
    if !operand_ends || !rest_intact {
        return None;
    }
    let term = middle.trim();
    let call = term.strip_prefix(['+', '-'])?.trim_start();
    let open = call.find('(')?;
    let callee = &call[..open];
    if callee.is_empty()
        || !callee
            .chars()
            .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
    {
        return None;
    }
    let arguments = call[open + 1..].strip_suffix(')')?;
    // The closing parenthesis must be the call's own.
    let mut depth = 0usize;
    for ch in arguments.chars() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    if depth != 0 {
        return None;
    }
    let arguments = split_top_level_args(arguments)
        .into_iter()
        .map(str::trim)
        .filter(|argument| !argument.is_empty())
        .collect();
    Some(CallTerm {
        callee,
        arguments,
        text: call,
    })
}

/// The bracket depth at the end of a line, outside string literals and a
/// trailing comment, or None when it closes more than it opens or ends
/// inside a string.
fn bracket_depth(line: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in line.chars() {
        match quote {
            Some(_) if escaped => escaped = false,
            Some(_) if ch == '\\' => escaped = true,
            Some(open) if ch == open => quote = None,
            Some(_) => {}
            None => match ch {
                '#' => break,
                '"' | '\'' => quote = Some(ch),
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth = depth.checked_sub(1)?,
                _ => {}
            },
        }
    }
    quote.is_none().then_some(depth)
}

/// Evidence that no strong related call activates the changed term.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PythonTermEvidence {
    /// The equality that would activate the term (`shipping_fee(subtotal_cents) != 0`).
    pub(super) discriminator: Option<String>,
    pub(super) observed_values: Vec<ValueFact>,
    pub(super) reason: String,
    /// The infection-stage summary the downgrade reports.
    pub(super) infection: String,
}

/// Inactive-term evidence for a changed line, or None when the change is not
/// one additive call term of the supported callee shape, or when any strong
/// related call leaves the term's value unresolved or nonzero.
pub(super) fn python_inactive_term_evidence(
    old_line: &str,
    new_line: &str,
    owner: &PythonOwner,
    owners: &[PythonOwner],
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<PythonTermEvidence> {
    if owner.owner_kind != Some(OwnerKind::Function) {
        return None;
    }
    let term = changed_call_term(old_line, new_line)?;
    // The callee is the file's one definition of that name, the owner does
    // not rebind the name, and no related test may replace it.
    let mut definitions = owners.iter().filter(|candidate| {
        candidate.file == owner.file
            && candidate.name == term.callee
            && candidate.qualified_name == term.callee
    });
    let callee = definitions.next()?;
    if definitions.next().is_some()
        || callee.owner_kind != Some(OwnerKind::Function)
        || owner
            .parameters
            .iter()
            .any(|parameter| parameter.name == term.callee)
        || owner
            .term_facts
            .bound_names
            .as_ref()
            .is_none_or(|bound| bound.iter().any(|name| name == term.callee))
        || related_candidates
            .iter()
            .any(|candidate| test_may_replace(candidate.test, term.callee))
    {
        return None;
    }
    let guard = callee.term_facts.guarded_return.as_ref()?;
    let position = callee
        .parameters
        .iter()
        .filter(|parameter| !parameter.keyword_only)
        .position(|parameter| parameter.name == guard.parameter)?;
    if term.arguments.len() != callee.parameters.len()
        || term
            .arguments
            .iter()
            .any(|argument| argument.starts_with('*') || argument.contains('='))
    {
        return None;
    }
    let argument = *term.arguments.get(position)?;
    let callee_constants = unrebound_constants(callee, related_candidates);
    let owner_constants = unrebound_constants(owner, related_candidates);
    let operand = static_operand(&guard.operand, &callee_constants)?;
    let then_value = static_operand(&guard.then_value, &callee_constants)?;
    let else_value = static_operand(&guard.else_value, &callee_constants)?;
    let rows = strong_owner_call_values(owner, related_candidates, focus)?;
    let rows = observed_term_call_rows(owner, related_candidates, focus, old_line, new_line, rows)?;
    if rows.is_empty() {
        return None;
    }
    let mut observed_values = Vec::new();
    let mut branches = std::collections::BTreeSet::new();
    for row in &rows {
        let value = argument_value(
            argument,
            row,
            &owner.term_facts.stable_parameters,
            &owner_constants,
        )?;
        let taken = compare(&value, guard.operator, &operand)?;
        let result = if taken { &then_value } else { &else_value };
        branches.insert(taken);
        if !is_zero(result) {
            return None;
        }
        observed_values.push(ValueFact {
            file: Some(row.file.clone()),
            line: row.line,
            text: row.text.clone(),
            value: format!("{argument} = {value}"),
            context: ValueContext::FunctionArgument,
        });
    }
    crate::analysis::classify::sort_value_facts(&mut observed_values);
    let values: Vec<&str> = observed_values
        .iter()
        .map(|fact| fact.value.as_str())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let condition = format!("{} {} {}", guard.parameter, guard.operator, guard.operand);
    let branch = branches
        .iter()
        .map(|taken| {
            if *taken {
                format!("returns {} when `{condition}`", guard.then_value)
            } else {
                format!("returns {} when not `{condition}`", guard.else_value)
            }
        })
        .collect::<Vec<_>>()
        .join(" and ");
    Some(PythonTermEvidence {
        infection: "Related tests reach the changed term, but every strong related test call gives it the value 0.".to_string(),
        discriminator: Some(format!("{} != 0", term.text)),
        reason: format!(
            "static evidence gives the changed term `{}` the value 0 in every strong related test call a strong assertion observes ({}; `{}` {branch}), so those calls read the same asserted result with or without it",
            term.text,
            values.join(", "),
            callee.name,
        ),
        observed_values,
    })
}

/// Keep only owner-call rows a strong assertion observes (#7562).
///
/// A discarded expression statement whose owner has no side-effecting store
/// of the changed expression is ignored. Any row whose observation is unclear
/// blocks the downgrade, as does an empty observed set.
fn observed_term_call_rows(
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    old_line: &str,
    new_line: &str,
    rows: Vec<PythonOwnerCallValues>,
) -> Option<Vec<PythonOwnerCallValues>> {
    let no_store = return_change_has_no_effect_store(old_line, new_line, owner);
    let mut observed = Vec::new();
    for row in rows {
        match call_observation(owner, related_candidates, focus, &row, no_store) {
            CallObservation::Observed => observed.push(row),
            CallObservation::Discarded => {}
            CallObservation::Unclear => return None,
        }
    }
    (!observed.is_empty()).then_some(observed)
}

/// Whether a strong assertion observes the result of the call `row`, in its
/// own expression or through the local the call binds. A call beside it is not
/// observed: `f(5)` before `assert f(2) == 0`.
pub(super) fn strong_assertion_observes(
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    row: CallRow,
) -> bool {
    call_observation(owner, related_candidates, focus, &row.into(), false)
        == CallObservation::Observed
}

/// How a strong related owner-call row is observed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CallObservation {
    /// The call sits in a strong assertion, or its result local is read by one.
    Observed,
    /// A top-level expression statement whose result is discarded, and the
    /// owner does not store the changed expression.
    Discarded,
    /// Nested, assigned-but-unread, passed on, or otherwise not established unused.
    Unclear,
}

fn call_observation(
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    row: &PythonOwnerCallValues,
    no_store: bool,
) -> CallObservation {
    let Some(candidate) = candidate_for_row(related_candidates, row) else {
        return CallObservation::Unclear;
    };
    let strong = strong_admitted_assertions(candidate.test, focus);
    if let Some(statement) = joined_statement(candidate.test, row.line, row.start) {
        return joined_call_observation(
            owner,
            candidate.test,
            &strong,
            (row.line, statement),
            no_store,
        );
    }
    if strong.iter().any(|assertion| assertion.line == row.line) {
        return CallObservation::Observed;
    }
    classify_body_call(owner, candidate.test, &strong, row, no_store)
        .unwrap_or(CallObservation::Unclear)
}

/// The same for a call whose `statement` shares its line with others: each is
/// read as if it had a line of its own (#21506).
fn joined_call_observation(
    owner: &PythonOwner,
    test: &PythonTest,
    strong: &[&PythonAssertion],
    (line, statement): (usize, &str),
    no_store: bool,
) -> CallObservation {
    if strong
        .iter()
        .any(|assertion| assertion.line == line && makes_assertion(statement, assertion))
    {
        return CallObservation::Observed;
    }
    let Ok(Mod::Module(module)) = parse(statement, Mode::Module, "<python-joined-call>") else {
        return CallObservation::Unclear;
    };
    if owner_call_count_on_line(statement, owner, test) > 1 {
        return CallObservation::Unclear;
    }
    match module.body.as_slice() {
        [Stmt::Expr(expr)] if no_store && is_owner_call_expr(&expr.value, owner, test) => {
            CallObservation::Discarded
        }
        // An assertion on the same line stands after the binding it reads.
        [Stmt::Assign(assign)] => bound_owner_result(assign, owner, test, strong, line - 1),
        [Stmt::AnnAssign(assign)] => annotated_owner_result(assign, owner, test, strong, line - 1),
        _ => CallObservation::Unclear,
    }
}

fn candidate_for_row<'a>(
    related_candidates: &'a [PythonRelatedCandidate<'a>],
    row: &PythonOwnerCallValues,
) -> Option<&'a PythonRelatedCandidate<'a>> {
    // Tests of two files can stand on the same lines.
    related_candidates.iter().find(|candidate| {
        let start = candidate.test.line;
        let end = start + candidate.test.body_text.lines().count().saturating_sub(1);
        candidate.test.file == row.file && (start..=end).contains(&row.line)
    })
}

fn strong_admitted_assertions<'a>(
    test: &'a PythonTest,
    focus: &PythonAssertionFocus,
) -> Vec<&'a PythonAssertion> {
    test.assertions
        .iter()
        .filter(|assertion| {
            focus.admits(assertion)
                && assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
        })
        .collect()
}

fn classify_body_call(
    owner: &PythonOwner,
    test: &PythonTest,
    strong: &[&PythonAssertion],
    row: &PythonOwnerCallValues,
    no_store: bool,
) -> Option<CallObservation> {
    let source = dedent_python(&test.body_text);
    let Mod::Module(module) = parse(&source, Mode::Module, "<python-term-call-body>").ok()? else {
        return None;
    };
    let body = test_function_body(module.body)?;
    let parsed = SourceText::new(&source);
    let source_line = row.line.checked_sub(test.line)? + 1;
    let offset = offset_of_line_code(&source, source_line)?;
    let covering = body
        .iter()
        .find(|stmt| range_contains(stmt.range(), offset))?;
    // Count on the full physical line, not `row.text`: the row text is a
    // display excerpt that is cut to a window on a very long line, and a cut
    // window would drop owner calls and let the line read as a single call.
    let full_line = source.lines().nth(source_line - 1).unwrap_or(&row.text);
    if owner_call_count_on_line(full_line.trim(), owner, test) > 1 {
        return Some(CallObservation::Unclear);
    }
    if strong_assertion_covers_stmt(covering, strong, test, &parsed) {
        return Some(CallObservation::Observed);
    }
    Some(match covering {
        Stmt::Expr(expr) if is_owner_call_expr(expr.value.as_ref(), owner, test) => {
            if no_store {
                CallObservation::Discarded
            } else {
                CallObservation::Unclear
            }
        }
        Stmt::Assign(assign) => bound_owner_result(assign, owner, test, strong, row.line),
        Stmt::AnnAssign(assign) => annotated_owner_result(assign, owner, test, strong, row.line),
        _ => CallObservation::Unclear,
    })
}

fn test_function_body(body: Vec<Stmt>) -> Option<Vec<Stmt>> {
    match body.len() {
        1 => match body.into_iter().next()? {
            Stmt::FunctionDef(function) => Some(function.body),
            Stmt::AsyncFunctionDef(function) => Some(function.body),
            other => Some(vec![other]),
        },
        _ => Some(body),
    }
}

fn strong_assertion_covers_stmt(
    stmt: &Stmt,
    strong: &[&PythonAssertion],
    test: &PythonTest,
    parsed: &SourceText<'_>,
) -> bool {
    let start = test.line + line_for_range_start(parsed, stmt.range()) - 1;
    let end = test.line + line_for_range_end(parsed, stmt.range()) - 1;
    strong
        .iter()
        .any(|assertion| assertion.line >= start && assertion.line <= end)
}

fn bound_owner_result(
    assign: &ast::StmtAssign,
    owner: &PythonOwner,
    test: &PythonTest,
    strong: &[&PythonAssertion],
    row_line: usize,
) -> CallObservation {
    let [target] = assign.targets.as_slice() else {
        return CallObservation::Unclear;
    };
    let Expr::Name(name) = target else {
        return CallObservation::Unclear;
    };
    if !is_owner_call_expr(assign.value.as_ref(), owner, test) {
        return CallObservation::Unclear;
    }
    later_strong_assertion_reads(strong, row_line, name.id.as_str())
}

fn annotated_owner_result(
    assign: &ast::StmtAnnAssign,
    owner: &PythonOwner,
    test: &PythonTest,
    strong: &[&PythonAssertion],
    row_line: usize,
) -> CallObservation {
    match (assign.target.as_ref(), assign.value.as_deref()) {
        (Expr::Name(name), Some(value)) if is_owner_call_expr(value, owner, test) => {
            later_strong_assertion_reads(strong, row_line, name.id.as_str())
        }
        _ => CallObservation::Unclear,
    }
}

fn later_strong_assertion_reads(
    strong: &[&PythonAssertion],
    row_line: usize,
    local: &str,
) -> CallObservation {
    if strong.iter().any(|assertion| {
        assertion.line > row_line && assertion_reads_local(&assertion.gate_text, local)
    }) {
        CallObservation::Observed
    } else {
        CallObservation::Unclear
    }
}

fn is_owner_call_expr(expr: &Expr, owner: &PythonOwner, test: &PythonTest) -> bool {
    let Expr::Call(call) = expr else {
        return false;
    };
    let Some(name) = expr_full_name(call.func.as_ref()) else {
        return false;
    };
    name == owner.name
        || test
            .imports
            .iter()
            .any(|import| import.imported == owner.name && import.alias == name)
        || name
            .rsplit_once('.')
            .is_some_and(|(_, last)| last == owner.name)
}

fn assertion_reads_local(text: &str, local: &str) -> bool {
    !local.is_empty()
        && text.match_indices(local).any(|(idx, _)| {
            has_identifier_boundary(text, idx, local.len()) && !text[..idx].ends_with('.')
        })
}

fn owner_call_count_on_line(line: &str, owner: &PythonOwner, test: &PythonTest) -> usize {
    owner_call_names(owner, test)
        .iter()
        .map(|name| call_arglists_with_offsets(line, name, false).len())
        .sum()
}

fn owner_call_names(owner: &PythonOwner, test: &PythonTest) -> Vec<String> {
    super::boundary::owner_call_names(owner, test, false)
}

fn return_change_has_no_effect_store(old_line: &str, new_line: &str, owner: &PythonOwner) -> bool {
    ChangedEffect::of(old_line, Some(new_line), owner, false).is_none()
        && ChangedEffect::of(new_line, Some(old_line), owner, false).is_none()
        && return_line_is_value_expression(old_line)
        && return_line_is_value_expression(new_line)
}

fn return_line_is_value_expression(line: &str) -> bool {
    let Some(rest) = line.trim().strip_prefix("return") else {
        return false;
    };
    let rest = rest.trim_start();
    if rest.is_empty() || rest.starts_with('(') {
        return false;
    }
    let ident_len = rest
        .find(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == '.'))
        .unwrap_or(rest.len());
    ident_len == 0 || !rest[ident_len..].trim_start().starts_with('(')
}

pub(super) fn offset_of_line_code(source: &str, line: usize) -> Option<TextSize> {
    if line == 0 {
        return None;
    }
    let start = if line == 1 {
        0
    } else {
        source
            .match_indices('\n')
            .nth(line - 2)
            .map(|(idx, _)| idx + 1)?
    };
    let rest = source.get(start..)?;
    let indent = rest
        .chars()
        .take_while(|ch| *ch == ' ' || *ch == '\t')
        .map(char::len_utf8)
        .sum::<usize>();
    u32::try_from(start.checked_add(indent)?)
        .ok()
        .map(TextSize::from)
}

fn range_contains(range: rustpython_parser::text_size::TextRange, offset: TextSize) -> bool {
    range.start() <= offset && offset < range.end()
}

fn dedent_python(source: &str) -> String {
    let min_indent = source
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    if min_indent == 0 {
        return source.to_string();
    }
    source
        .lines()
        .map(|line| line.get(min_indent..).unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The literal a call argument takes in one owner call: a literal, an owner
/// parameter the call binds and the body never rebinds, or an unrebound
/// owner-module constant.
fn argument_value(
    argument: &str,
    row: &PythonOwnerCallValues,
    stable_parameters: &[String],
    constants: &[super::module_constants::PythonModuleConstant],
) -> Option<String> {
    if stable_parameters.iter().any(|name| name == argument) {
        return row.values.get(argument).cloned();
    }
    literal_value(argument).or_else(|| static_operand(argument, constants))
}

/// Whether a related test may replace the callee at runtime: it patches,
/// `setattr`s or assigns an attribute of that name, or its file writes a
/// dynamic namespace.
fn test_may_replace(test: &super::PythonTest, callee: &str) -> bool {
    test.constant_rebinding.assigns_attribute(callee)
        || test
            .decorators
            .iter()
            .any(|decorator| decorator.contains("patch"))
        || (mentions_identifier(&test.body_text, callee)
            && ["patch", "setattr", "monkeypatch"]
                .into_iter()
                .any(|writer| mentions_identifier(&test.body_text, writer)))
}

fn integer(value: &str) -> Option<i128> {
    value.replace('_', "").parse().ok()
}

fn compare(left: &str, operator: &str, right: &str) -> Option<bool> {
    let (left, right) = (integer(left)?, integer(right)?);
    Some(match operator {
        "<" => left < right,
        "<=" => left <= right,
        ">" => left > right,
        ">=" => left >= right,
        "==" => left == right,
        "!=" => left != right,
        _ => return None,
    })
}

/// Integer zero only: adding `0.0` to an integer changes its type.
fn is_zero(value: &str) -> bool {
    integer(value) == Some(0)
}

#[cfg(test)]
mod tests;
