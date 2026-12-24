//! The arm a non-arm seam sits in (#15401).
//!
//! A `return_value` seam on `(true, false) => return Ordering::Greater,` runs
//! only when the owner's `match` selects that arm, so a call to the owner is
//! not activation of it. This module finds the match arm(s) whose body holds
//! a seam's line and, for the one scrutinee shape the shared
//! [`super::ArmSelector`] does not read, a tuple of `param.is_empty()` calls,
//! reads which arm a related test's literal string arguments select. Every
//! other arm reads through `ArmSelector` at the arm's head line; an arm that
//! neither reads as selected is unknown, never credited.

use super::{
    FunctionSummary, TestSummary, is_call_or_plain_value_use, line_starts_of,
    mask_comments_and_strings, match_always_runs, owner_calls_in, owner_has_self_parameter,
    parameter_declaration, parameter_name, whole_word_offsets,
};
use crate::analysis::classify::activation::function_parameters;

/// One match arm whose body holds a seam's line.
pub(in crate::analysis) struct EnclosingArm {
    /// The line the arm starts on: the head `ArmSelector` reads.
    pub(in crate::analysis) head_line: usize,
    /// Whether the arm is the first arm to start on `head_line`. The shared
    /// `ArmSelector` reads a line's text up to its first `=>`, which on a
    /// line holding several arms (`true => 1, false => 2,`) is the first
    /// arm's pattern, so only that arm may take its reading (#16945).
    pub(in crate::analysis) first_on_head_line: bool,
    /// Whether a `#[cfg(..)]` no build satisfies strips the arm: it never
    /// runs, so no input selects it (#16945).
    pub(in crate::analysis) stripped: bool,
    /// The arm's reading as a tuple of emptiness probes, when its match
    /// scrutinee is one.
    pub(in crate::analysis) emptiness: Option<EmptinessTupleArm>,
}

/// An arm of `match (a.is_empty(), b.is_empty()) { (true, false) => .. }`
/// over string parameters of the owner.
pub(in crate::analysis) struct EmptinessTupleArm {
    /// The call-argument index of each tuple slot's parameter.
    parameters: Vec<usize>,
    /// The patterns of every arm up to and including this one.
    patterns: Vec<Vec<Slot>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    Is(bool),
    Any,
}

impl EmptinessTupleArm {
    /// Whether some direct owner call of `test` passes string literals that
    /// the match runs this arm for: its slots all match and no earlier arm's
    /// slots do. A mention that may rebind the owner's name credits nothing.
    pub(in crate::analysis) fn some_call_selects(
        &self,
        owner: &FunctionSummary,
        local_roots: &[String],
        test: &TestSummary,
    ) -> bool {
        let masked = mask_comments_and_strings(&test.body);
        let mentions = whole_word_offsets(&masked, &owner.name);
        if !mentions
            .iter()
            .all(|offset| is_call_or_plain_value_use(&masked, *offset, &owner.name))
        {
            return false;
        }
        let method = owner.item.has_self_param || owner_has_self_parameter(owner);
        line_starts_of(&test.body, &mentions)
            .into_iter()
            // Only a call the test always runs selects the arm: a call
            // under `if false`, in a loop, closure or match arm, or after
            // an early exit may never execute.
            .filter(|line_start| call_line_always_runs(&masked, *line_start))
            .any(|line_start| {
                let line_end = test.body[line_start..]
                    .find('\n')
                    .map_or(test.body.len(), |offset| line_start + offset);
                // Every mention on the line must sit where Rust evaluates it
                // on each pass: an assertion's compared operands, a `let`
                // initializer or a bare call statement, never a message
                // argument or another macro's input.
                let Some((from, to)) = evaluated_span(&masked[line_start..line_end]) else {
                    return false;
                };
                if !mentions
                    .iter()
                    .filter(|offset| (line_start..line_end).contains(*offset))
                    .all(|offset| (line_start + from..line_start + to).contains(offset))
                {
                    return false;
                }
                let line = &test.body[line_start..line_end];
                let calls = owner_calls_in(line, &owner.name, method, local_roots, None);
                let line_mentions = mentions
                    .iter()
                    .filter(|offset| (line_start..line_end).contains(*offset))
                    .count();
                calls.len() == line_mentions
                    && calls
                        .iter()
                        .any(|call| self.selects_arguments(&call.arguments))
            })
    }

    fn selects_arguments(&self, arguments: &[&str]) -> bool {
        let mut empties = Vec::with_capacity(self.parameters.len());
        for index in &self.parameters {
            let Some(empty) = arguments.get(*index).and_then(|a| literal_string_empty(a)) else {
                return false;
            };
            empties.push(empty);
        }
        let Some((last, earlier)) = self.patterns.split_last() else {
            return false;
        };
        let matches = |slots: &[Slot]| {
            slots.iter().zip(&empties).all(|(slot, empty)| match slot {
                Slot::Is(value) => value == empty,
                Slot::Any => true,
            })
        };
        matches(last) && !earlier.iter().any(|slots| matches(slots))
    }
}

/// Whether the test-body line starting at `line_start` is read as a
/// statement the test runs on every pass: every `{` before it is closed
/// again except the body's own, the statement starts on this line (the text
/// before it ends with `;`, `{` or `}`, and the line before is not an
/// attribute such as `#[cfg(..)]`), nothing before it returns, breaks or
/// continues, and the line itself holds no block, closure, branch, loop or
/// short-circuit operand (`&&`, `||`).
/// An earlier failing assertion ends the test as a failure, so it does not
/// hide the call. `masked` is the body with comments and strings masked.
fn call_line_always_runs(masked: &str, line_start: usize) -> bool {
    let Some(body_open) = masked.find('{') else {
        return false;
    };
    let Some(before) = masked.get(body_open + 1..line_start) else {
        return false;
    };
    // Every bracket kind counts: a line inside an unclosed `name!(` or
    // `name![` invocation (`stringify!(\n {};\n call()\n)`) is macro
    // input, not a statement, even when the line before ends in `;`.
    let mut depth = 0usize;
    for ch in before.chars() {
        match ch {
            '{' | '(' | '[' => depth += 1,
            '}' | ')' | ']' => match depth.checked_sub(1) {
                Some(next) => depth = next,
                None => return false,
            },
            _ => {}
        }
    }
    let line_end = masked[line_start..]
        .find('\n')
        .map_or(masked.len(), |offset| line_start + offset);
    let line = &masked[line_start..line_end];
    let statement_starts = before
        .trim_end()
        .chars()
        .next_back()
        .is_none_or(|ch| matches!(ch, ';' | '{' | '}'));
    let after_attribute = before
        .trim_end()
        .rsplit('\n')
        .next()
        .is_some_and(|previous| previous.trim_start().starts_with('#'));
    depth == 0
        && statement_starts
        && !after_attribute
        && !line.contains(['|', '{', '}'])
        && !line.contains("&&")
        // An attribute anywhere on the line may disable the statement
        // holding the call (`a(); #[cfg(any())] let _ = b();`).
        && !line.contains('#')
        && [
            "return", "break", "continue", "loop", "while", "for", "if", "match",
        ]
        .iter()
        .all(|keyword| whole_word_offsets(line, keyword).is_empty())
        && ["return", "break", "continue"]
            .iter()
            .all(|keyword| whole_word_offsets(before, keyword).is_empty())
}

/// The byte range of `line` (masked) that Rust evaluates whenever the
/// statement runs: the compared operands of `assert_eq!` / `assert_ne!`, the
/// condition of `assert!`, the initializer of a `let`, or a whole statement
/// that calls no macro. Message arguments and any other macro's input are
/// not in it, so a call there credits nothing. `None` for any other line.
fn evaluated_span(line: &str) -> Option<(usize, usize)> {
    let indent = line.len() - line.trim_start().len();
    let text = &line[indent..];
    for (opener, operands) in [("assert_eq!(", 2), ("assert_ne!(", 2), ("assert!(", 1)] {
        if let Some(rest) = text.strip_prefix(opener) {
            let start = indent + opener.len();
            let mut depth = 0usize;
            let mut commas = 0;
            for (at, ch) in rest.char_indices() {
                match ch {
                    '(' | '[' => depth += 1,
                    ')' | ']' if depth == 0 => {
                        return no_nested_macro(&rest[..at]).then_some((start, start + at));
                    }
                    ')' | ']' => depth -= 1,
                    ',' if depth == 0 => {
                        commas += 1;
                        if commas == operands {
                            return no_nested_macro(&rest[..at]).then_some((start, start + at));
                        }
                    }
                    _ => {}
                }
            }
            return None;
        }
    }
    let (start, expression) = match text.strip_prefix("let ") {
        Some(binding) => {
            let equals = binding.find(" = ")?;
            let start = indent + "let ".len() + equals + " = ".len();
            (start, &line[start..])
        }
        None => (indent, text),
    };
    (!expression.contains('!')).then_some((start, line.len()))
}

/// Whether `operands` (masked) invoke no macro. A nested macro may consume
/// its input without evaluating it (`stringify!(..)`), so a call inside one
/// is not read as run. Rather than recognising identifiers (Rust's
/// `XID_Continue` admits connector punctuation such as U+203F), a bang
/// before an opening delimiter counts as unary negation only when the
/// previous token, past trivia, is an opening delimiter, a comma, an
/// operator, or nothing; any other spelling fails closed as a possible
/// macro. Comments arrive masked to spaces. `!=` is never an invocation.
fn no_nested_macro(operands: &str) -> bool {
    const UNARY_AFTER: &[char] = &[
        '(', '[', '{', ',', ';', '=', '!', '&', '|', '<', '>', '+', '-', '*', '/', '%', '^',
    ];
    !operands.char_indices().any(|(at, ch)| {
        ch == '!'
            && operands[at + 1..].trim_start().starts_with(['(', '[', '{'])
            && operands[..at]
                .trim_end()
                .chars()
                .next_back()
                .is_some_and(|before| !UNARY_AFTER.contains(&before))
    })
}

/// Whether `argument` is one plain string literal, and if so whether it is
/// empty. Anything else (a variable, a raw or byte string, a call) is not
/// read.
fn literal_string_empty(argument: &str) -> Option<bool> {
    let inner = argument.trim().strip_prefix('"')?.strip_suffix('"')?;
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return None,
            '\\' => {
                chars.next()?;
            }
            _ => {}
        }
    }
    Some(inner.is_empty())
}

/// The first-segment roots a free owner call may be qualified by: the
/// crate-relative keywords, the owner's impl type and each workspace
/// package, as the arm selector reads them.
pub(in crate::analysis) fn owner_local_roots(
    owner: &FunctionSummary,
    package_names: &std::collections::BTreeSet<String>,
) -> Vec<String> {
    let mut roots = ["crate", "self", "super", "Self"]
        .map(str::to_string)
        .to_vec();
    if let crate::analysis::facts::FunctionImplContext::Impl { self_type } = &owner.impl_context
        && let Some(type_name) = self_type
            .split('<')
            .next()
            .and_then(|path| path.rsplit("::").next())
            .map(str::trim)
            .filter(|name| !name.is_empty())
    {
        roots.push(type_name.to_string());
    }
    for name in package_names {
        roots.push(name.clone());
        roots.push(name.replace('-', "_"));
    }
    roots
}

/// Every `match` arm of `owner` whose body holds the seam at `line`,
/// outermost first. Empty when the line sits in no arm, or when the body
/// does not parse.
///
/// `column` is the seam's 1-based character column on `line`, when known.
/// Several arms can share one line (`true => return 1, false => return 2,`),
/// so the column keeps only the arm whose body actually holds the seam
/// (#16945). Without a column, or on the owner's first line (whose text in
/// the body may not start at the source line's first column), every arm
/// whose body spans the line is kept: an extra arm only withholds credit.
#[cfg(feature = "lang-rust")]
pub(in crate::analysis) fn enclosing_arms(
    owner: &FunctionSummary,
    line: usize,
    column: Option<usize>,
) -> Vec<EnclosingArm> {
    use ra_ap_syntax::{AstNode, ast};
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(&owner.body) else {
        return Vec::new();
    };
    let tree = parse.tree();
    let body = owner.body.as_str();
    let line_at = |offset: ra_ap_syntax::TextSize| {
        owner.start_line
            + body[..usize::from(offset)]
                .bytes()
                .filter(|b| *b == b'\n')
                .count()
    };
    // The 1-based character column of a body offset on its source line, or
    // `None` on the body's first line.
    let column_at = |offset: ra_ap_syntax::TextSize| {
        let offset = usize::from(offset);
        let line_start = body[..offset].rfind('\n')? + 1;
        Some(body[line_start..offset].chars().count() + 1)
    };
    // Whether the code between the start of `offset`'s line and `offset` is
    // only whitespace: no other arm (or other code) precedes it there.
    // Comments do not count (`/* small */ Size::Small => ...` is still the
    // line's first arm), so the prefix is read from the masked body, whose
    // byte offsets and newlines match `body`.
    let masked_for_prefix = mask_comments_and_strings(body);
    let first_on_line = |offset: ra_ap_syntax::TextSize| {
        let offset = usize::from(offset);
        let line_start = body[..offset].rfind('\n').map_or(0, |at| at + 1);
        masked_for_prefix
            .get(line_start..offset)
            .is_some_and(|prefix| prefix.trim().is_empty())
    };
    let mut arms = Vec::new();
    for node in tree.syntax().descendants() {
        let Some(arm) = ast::MatchArm::cast(node) else {
            continue;
        };
        let Some(expr) = arm.expr() else {
            continue;
        };
        let range = expr.syntax().text_range();
        // The arm spans from its head (attributes, pattern and guard) to the
        // end of its body: a seam in a guard on its own line above the body
        // runs only when the `match` reaches the arm too (#16945 review).
        let head = arm.syntax().text_range().start();
        let (first, last) = (line_at(head), line_at(range.end()));
        if line < first || line > last {
            continue;
        }
        if let Some(column) = column {
            // The arm's body ends before the seam starts on the shared line,
            // or the whole arm (its pattern and guard included) starts after
            // it: the seam belongs to another arm. A seam in the arm's own
            // pattern or guard keeps the arm, since it runs only when the
            // `match` reaches that arm.
            if line == last && column_at(range.end()).is_some_and(|end| column >= end) {
                continue;
            }
            if line == line_at(head) && column_at(head).is_some_and(|start| column < start) {
                continue;
            }
        }
        arms.push(EnclosingArm {
            head_line: line_at(head),
            first_on_head_line: first_on_line(head),
            stripped: arm_configuration(&arm) == ArmConfiguration::Stripped,
            emptiness: emptiness_tuple_arm(owner, &arm),
        });
    }
    arms
}

#[cfg(not(feature = "lang-rust"))]
pub(in crate::analysis) fn enclosing_arms(
    _owner: &FunctionSummary,
    _line: usize,
    _column: Option<usize>,
) -> Vec<EnclosingArm> {
    Vec::new()
}

#[cfg(feature = "lang-rust")]
fn emptiness_tuple_arm(
    owner: &FunctionSummary,
    arm: &ra_ap_syntax::ast::MatchArm,
) -> Option<EmptinessTupleArm> {
    use ra_ap_syntax::{
        AstNode,
        ast::{self, HasArgList, HasName},
    };
    // The match must sit in the owner itself (the one top-level function of
    // the parsed body), not in a function nested inside it.
    let function = arm.syntax().ancestors().find_map(ast::Fn::cast)?;
    if function.name()?.text() != owner.name
        || function
            .syntax()
            .parent()
            .and_then(ast::SourceFile::cast)
            .is_none()
    {
        return None;
    }
    let list = arm.syntax().parent().and_then(ast::MatchArmList::cast)?;
    let matched = list.syntax().parent().and_then(ast::MatchExpr::cast)?;
    // The arm reading says which arm runs once the match runs; it credits
    // nothing unless every call of the owner reaches the match (no earlier
    // return, branch, loop, closure or `?`), as `ArmSelector` requires.
    let match_start = usize::from(matched.syntax().text_range().start());
    let masked_body = mask_comments_and_strings(&owner.body);
    if !masked_body
        .get(..match_start)
        .is_some_and(match_always_runs)
    {
        return None;
    }
    let ast::Expr::TupleExpr(scrutinee) = matched.expr()? else {
        return None;
    };
    let declared_parameters = function_parameters(owner);
    let mut parameters = Vec::new();
    for field in scrutinee.fields() {
        let ast::Expr::MethodCallExpr(call) = field else {
            return None;
        };
        if call.name_ref()?.text() != "is_empty" || call.arg_list()?.args().next().is_some() {
            return None;
        }
        let ast::Expr::PathExpr(receiver) = call.receiver()? else {
            return None;
        };
        let name = receiver.path()?.as_single_name_ref()?.text().to_string();
        let index = declared_parameters
            .iter()
            .position(|candidate| parameter_name(candidate) == name)?;
        let declared = parameter_declaration(owner, &name)?;
        // Only a string parameter receives the string literals read below.
        if !declared
            .type_name
            .as_deref()
            .is_some_and(|ty| matches!(ty, "str" | "String"))
            || declared.qualified
            || declared.mutable
            || function.syntax().descendants().any(|node| {
                // A binding of the name outside the owner's own signature (a
                // `let`, a closure parameter, a pattern) may shadow the
                // parameter.
                ast::IdentPat::cast(node.clone())
                    .is_some_and(|pat| pat.name().is_some_and(|n| n.text() == name))
                    && !node.ancestors().any(|ancestor| {
                        ast::ParamList::can_cast(ancestor.kind())
                            && ancestor.parent().as_ref() == Some(function.syntax())
                    })
            })
        {
            return None;
        }
        parameters.push(index);
    }
    let width = parameters.len();
    let mut patterns = Vec::new();
    for candidate in list.arms() {
        // rustc strips an arm whose `#[cfg(..)]` no build satisfies
        // (`#[cfg(any())]`), so it takes no input and a later arm with the
        // same pattern is the first match (#16945). An arm under any other
        // `cfg` or `cfg_attr` may or may not exist, so nothing reads.
        match arm_configuration(&candidate) {
            ArmConfiguration::Present => {}
            ArmConfiguration::Stripped if candidate.syntax() != arm.syntax() => continue,
            ArmConfiguration::Stripped | ArmConfiguration::Unknown => return None,
        }
        // An earlier arm that cannot be read may take any input first.
        if candidate.guard().is_some() {
            return None;
        }
        let ast::Pat::TuplePat(tuple) = candidate.pat()? else {
            return None;
        };
        let mut slots = Vec::new();
        for field in tuple.fields() {
            slots.push(match field {
                ast::Pat::WildcardPat(_) => Slot::Any,
                ast::Pat::LiteralPat(literal) => match literal.literal()?.kind() {
                    ast::LiteralKind::Bool(value) => Slot::Is(value),
                    _ => return None,
                },
                _ => return None,
            });
        }
        if slots.len() != width {
            return None;
        }
        patterns.push(slots);
        if candidate.syntax() == arm.syntax() {
            return Some(EmptinessTupleArm {
                parameters,
                patterns,
            });
        }
    }
    None
}

/// Whether a match arm is compiled, read from its outer attributes.
#[cfg(feature = "lang-rust")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ArmConfiguration {
    /// No `cfg` or `cfg_attr` attribute: the arm is always compiled.
    Present,
    /// A `#[cfg(..)]` that no build satisfies strips the arm.
    Stripped,
    /// A `cfg` or `cfg_attr` the reading cannot settle, or an attribute
    /// that is not a lint level: the arm may or may not be compiled.
    Unknown,
}

#[cfg(feature = "lang-rust")]
fn arm_configuration(arm: &ra_ap_syntax::ast::MatchArm) -> ArmConfiguration {
    use ra_ap_syntax::{AstNode, ast::HasAttrs};
    let mut configuration = ArmConfiguration::Present;
    for attr in arm.attrs() {
        let text = attr.syntax().text().to_string();
        if crate::analysis::facts::cfg_predicates::attribute_disables_every_build(&text) {
            configuration = ArmConfiguration::Stripped;
            continue;
        }
        let name = attr
            .path()
            .and_then(|path| path.as_single_name_ref())
            .map(|name| name.text().to_string());
        // A lint level changes no input the arm takes; anything else, a
        // `cfg` with an unsettled predicate included, may.
        if !matches!(
            name.as_deref(),
            Some("allow" | "warn" | "deny" | "forbid" | "expect")
        ) {
            return ArmConfiguration::Unknown;
        }
    }
    configuration
}
