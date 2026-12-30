//! #21357: the value of a changed `match` arm, decided by evaluation.
//!
//! `"m" => Some(1000000),` produces a finding for the arm and one for the
//! value it returns. The arm's own reading does not ask what the function
//! returned before, so the value cannot borrow it. This module reads the
//! function twice, as it is and with the finding's line put back, and asks
//! which value each version returns for a test's literal input. A test
//! notices the line when its exact expected value is the new result and not
//! the old one. When the diff changes more of the function, the function as it
//! was before the whole diff must return something else too: with two arms
//! swapped, putting one line back drops an arm that was there all along.
//!
//! Closed form: a free function whose whole body is one `match` on a
//! parameter, literal patterns, and an arm written on one line. Anything else
//! produces no answer, and the finding keeps its ordinary reading.

use super::operand_pin::signature_leaves_primitive_name;
use super::owner_pin::{
    OwnerPinSyntax, builtin_type_unshadowed, declared_return_type, targeted_free_call_reaches_owner,
};
use super::reveal::{assertion_comparison_operands, split_top_level_arguments};
use crate::analysis::diff::{ChangedFile, reconstruct_old_source};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionImplContext, FunctionSummary, OracleFact, TestSummary};
use crate::analysis::rust_index::{RustIndex, find_file_facts};
use crate::analysis::syntax::parse_clean_source_file;
use crate::domain::{Probe, ProbeFamily};
use ra_ap_syntax::{
    AstNode, ast,
    ast::{
        ArithOp, BinaryOp, HasArgList, HasAttrs, HasGenericParams, HasName, LiteralKind, UnaryOp,
    },
};
use std::collections::BTreeSet;

const MAX_OWNER_BYTES: usize = 16384;
const MAX_TESTS: usize = 32;

/// The test that notices the changed arm's value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis) struct ArmValueFlow {
    pub owner: String,
    /// The arm's value, as written.
    pub value: String,
    pub value_line: usize,
    pub test: String,
    pub file: std::path::PathBuf,
    pub line: usize,
    pub assertion: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Value {
    Int(i128),
    Bool(bool),
    Char(char),
    Str(String),
    /// `Some(..)`, `None`, `Ok(..)` or `Err(..)`.
    Variant(&'static str, Option<Box<Value>>),
    /// A value this module does not read. It equals and differs from nothing.
    Unread,
}

impl Value {
    fn is_read(&self) -> bool {
        match self {
            Self::Unread => false,
            Self::Variant(_, Some(payload)) => payload.is_read(),
            _ => true,
        }
    }

    fn differs(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Variant(left, _), Self::Variant(right, _)) if left != right => true,
            (Self::Variant(_, Some(left)), Self::Variant(_, Some(right))) => left.differs(right),
            _ => self.is_read() && other.is_read() && self != other,
        }
    }
}

/// `match <parameter> { .. }`, the whole body of the function.
struct MatchBody {
    /// The scrutinee's position among the parameters.
    position: usize,
    /// The scrutinee's primitive type, without its `&`.
    scrutinee: String,
    parameters: usize,
    arms: Vec<Arm>,
}

struct Arm {
    /// The inputs the arm takes; `None` for a guard, an attribute or a
    /// pattern this module does not read.
    takes: Option<Pattern>,
    /// `None` when evaluating the value may leave the function.
    value: Option<Value>,
    text: String,
    span: std::ops::Range<usize>,
}

enum Pattern {
    Any,
    Literals(Vec<Value>),
}

pub(in crate::analysis) fn evaluate_arm_value_flow(
    probe: &Probe,
    owner: &FunctionSummary,
    changed: &ChangedFile,
    tests: &[&TestSummary],
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
    workspace_complete: bool,
) -> Option<ArmValueFlow> {
    if !workspace_complete
        || !matches!(
            probe.family,
            ProbeFamily::ReturnValue | ProbeFamily::ErrorPath
        )
        || !matches!(owner.impl_context, FunctionImplContext::Free)
        || tests.is_empty()
        || tests.len() > MAX_TESTS
        || owner.body.len() > MAX_OWNER_BYTES
    {
        return None;
    }
    let line = probe.location.line;
    let at = line.checked_sub(owner.start_line)?;
    let base = with_line_put_back(probe, owner, changed, at)?;
    let declared = declared_return_type(&owner.body)?;
    let reader = Reader::returning(&declared);
    let new = reader.match_body(&owner.body)?;
    let before = before_the_diff(owner, changed)?;
    // The reader knows the width of one return type.
    if declared_return_type(&before)? != declared
        || changed
            .removed_lines
            .iter()
            .any(|removed| may_have_bound_the_call(&removed.text, &owner.name))
    {
        return None;
    }
    let olds = [reader.match_body(&base)?, reader.match_body(&before)?];
    if olds.iter().any(|old| {
        (new.position, new.parameters, &new.scrutinee)
            != (old.position, old.parameters, &old.scrutinee)
    }) {
        return None;
    }
    let changed_arm = arm_on_line(&new, &owner.body, at)?;
    let (head, _) = declared.split_once('<')?;
    if !matches!(head, "Option" | "Result")
        || !builtin_type_unshadowed(head, index, syntax)
        || !signature_leaves_primitive_name(&new.scrutinee, owner, index)
    {
        return None;
    }
    tests
        .iter()
        .filter(|test| targeted_free_call_reaches_owner(test, owner, None, index, syntax))
        .find_map(|test| {
            let oracle = noticing_assertion(
                test,
                owner,
                (&reader, changed_arm),
                (&new, &olds),
                (index, syntax),
            )?;
            Some(ArmValueFlow {
                owner: owner.name.clone(),
                value: changed_arm.text.clone(),
                value_line: line,
                test: test.name.clone(),
                file: test.file.clone(),
                line: test.start_line,
                assertion: oracle.text.clone(),
            })
        })
        // Last: it reads every file of the workspace.
        .filter(|_| !syntax.std_names_rebound(|| std_names_are_rebound(index)))
        .filter(|_| !old_file_rebinds_std_names(changed, index))
}

/// [`std_names_are_rebound`], read once a run.
pub(in crate::analysis) fn std_names_may_be_rebound(
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
) -> bool {
    syntax.std_names_rebound(|| std_names_are_rebound(index))
}

/// Whether the workspace gives a std variant's or a primitive type's name, or a
/// std macro's, another meaning: `fn Some(..)`, `const None: ..`, `use wrap as Ok`,
/// `macro_rules! format`, or a `use` of a variant's name from anywhere but
/// std's `Option` and `Result`.
pub(super) fn std_names_are_rebound(index: &RustIndex) -> bool {
    index
        .files()
        .values()
        .any(|facts| rebinds_std_names(&facts.source))
}

/// The same question for the owner's file before the diff: a removed
/// `use .. as None` gave the old arms another value than they spell. Only a
/// removed line can hold a name the current file does not.
pub(super) fn old_file_rebinds_std_names(changed: &ChangedFile, index: &RustIndex) -> bool {
    !changed.removed_lines.is_empty()
        && find_file_facts(index, &changed.path)
            .and_then(|facts| reconstruct_old_source(&facts.source, changed))
            .is_none_or(|old| rebinds_std_names(&old))
}

fn rebinds_std_names(source: &str) -> bool {
    let masked = mask_comments_and_strings(source);
    let mut before = "";
    masked.split(';').any(imports_another_variant)
        || masked
            .split(is_boundary)
            // `r#Some` splits into `r` and `Some`.
            .filter(|word| !word.is_empty() && *word != "r")
            .any(|word| {
                let rebinds = match word {
                    "Some" | "None" | "Ok" | "Err" => {
                        matches!(before, "fn" | "const" | "static" | "as")
                    }
                    "format" | "vec" | "matches" | "panic" | "assert" => {
                        matches!(before, "macro_rules" | "as")
                    }
                    "bool" | "char" | "str" | "u8" | "u16" | "u32" | "u64" | "u128" | "usize"
                    | "i8" | "i16" | "i32" | "i64" | "i128" | "isize" | "f32" | "f64" => {
                        matches!(before, "type" | "struct" | "enum")
                    }
                    _ => false,
                };
                before = word;
                rebinds
            })
}

/// Whether the text before a `;` ends in a `use` that names a variant beside
/// anything but std's path to it: `use shadow::None`. The item behind it may
/// come from a macro or from a file ripr does not index.
fn imports_another_variant(statement: &str) -> bool {
    statement.match_indices("use").any(|(at, keyword)| {
        let tree = &statement[at + keyword.len()..];
        let mut words = tree.split(is_boundary).filter(|word| !word.is_empty());
        !statement[..at].ends_with(is_word)
            && !tree.starts_with(is_word)
            && !tree.contains(['(', '=', '<'])
            && words
                .clone()
                .any(|word| matches!(word, "Some" | "None" | "Ok" | "Err"))
            && !words.all(|word| {
                matches!(
                    word,
                    "std"
                        | "core"
                        | "option"
                        | "result"
                        | "Option"
                        | "Result"
                        | "self"
                        | "Some"
                        | "None"
                        | "Ok"
                        | "Err"
                )
            })
    })
}

fn is_word(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

fn is_boundary(character: char) -> bool {
    !is_word(character)
}

/// Whether a removed line may have made the test's call of `owner` reach
/// another function: it holds a `cfg`, a `mod`, a glob, another `fn <owner>`,
/// or the name anywhere but in a call. A removed `assert_eq` that is no call
/// may have made the assertion another one.
pub(in crate::analysis) fn may_have_bound_the_call(removed: &str, owner: &str) -> bool {
    let text = mask_comments_and_strings(removed);
    if ["cfg(", "cfg_attr(", "cfg!", "cfg_if!", "cfg_select!", "::*"]
        .iter()
        .any(|mark| text.contains(mark))
    {
        return true;
    }
    let mut before = "";
    text.split_inclusive(is_boundary).any(|piece| {
        let word = piece.trim_end_matches(is_boundary);
        if word.is_empty() {
            return false;
        }
        let is_call = piece.ends_with('(') && before != "fn";
        before = word;
        word == "mod"
            || (word == owner && !is_call)
            || (word == "assert_eq" && !piece.ends_with('!'))
    })
}

/// The owner's text before the whole diff, from its signature on. The line
/// that names the function must be one the diff keeps: the old lines after it
/// are then this function's, and the caller refuses text that is not one whole
/// function. When the diff writes the signature too, the lines it removes here
/// may be another function's, and this function may have stood elsewhere.
fn before_the_diff(owner: &FunctionSummary, changed: &ChangedFile) -> Option<String> {
    let signature = format!("fn {}", owner.name);
    let named = owner.start_line
        + mask_comments_and_strings(&owner.body)
            .lines()
            .position(|line| {
                line.split_once(&signature)
                    .is_some_and(|(_, after)| !after.starts_with(is_word))
            })?;
    let added: BTreeSet<usize> = changed
        .added_lines
        .iter()
        .map(|added| added.new_side_line)
        .filter(|line| (owner.start_line..=owner.end_line).contains(line))
        .collect();
    if added.contains(&named) {
        return None;
    }
    let removed_at = |line: usize| {
        changed
            .removed_lines
            .iter()
            .filter(move |removed| removed.new_side_line == line)
            .map(|removed| removed.text.as_str())
    };
    let mut lines = Vec::new();
    for (line, text) in (owner.start_line..).zip(owner.body.lines()) {
        if line < named {
            continue;
        }
        // Lines removed just above the signature stood outside the function.
        if line > named {
            lines.extend(removed_at(line));
        }
        if !added.contains(&line) {
            lines.push(text);
        }
    }
    if added.contains(&owner.end_line) {
        lines.extend(removed_at(owner.end_line + 1));
    }
    Some(lines.join("\n"))
}

/// The owner's text with only the finding's line as it was: the line it
/// replaced, or no line. No answer when the diff removes lines here that it
/// does not pair with this one.
fn with_line_put_back(
    probe: &Probe,
    owner: &FunctionSummary,
    changed: &ChangedFile,
    at: usize,
) -> Option<String> {
    let line = probe.location.line;
    changed
        .added_lines
        .iter()
        .find(|added| added.new_side_line == line)?;
    let counterpart = changed.replaced_line_counterpart(line);
    if counterpart.is_none()
        && (probe.after.is_none()
            || changed.removed_lines.iter().any(|removed| {
                (owner.start_line + 1..=owner.end_line).contains(&removed.new_side_line)
            }))
    {
        return None;
    }
    // A finding for the removed text belongs to this line only when the pair does.
    if probe.after.is_none()
        && !counterpart.is_some_and(|removed| removed.text.contains(probe.expression.trim()))
    {
        return None;
    }
    let mut lines: Vec<&str> = owner.body.lines().collect();
    match counterpart {
        Some(removed) => *lines.get_mut(at)? = removed.text.as_str(),
        None if at < lines.len() => {
            lines.remove(at);
        }
        None => return None,
    }
    Some(lines.join("\n"))
}

/// The arm that stands alone on the owner's line `at`, a comment
/// after it aside.
fn arm_on_line<'a>(body: &'a MatchBody, text: &str, at: usize) -> Option<&'a Arm> {
    let start: usize = text.split_inclusive('\n').take(at).map(str::len).sum();
    let line = text.get(start..)?.lines().next()?;
    let end = start + line.len();
    let mut on_line = body
        .arms
        .iter()
        .filter(|arm| arm.span.start < end && start < arm.span.end);
    let (Some(arm), None) = (on_line.next(), on_line.next()) else {
        return None;
    };
    let before = text.get(start..arm.span.start)?;
    let after = mask_comments_and_strings(text.get(arm.span.end..end)?);
    (before.trim().is_empty() && after.trim().trim_start_matches(',').trim().is_empty())
        .then_some(arm)
}

/// The assertion of `test` that holds with the new body and with no old one.
/// Every readable assertion of the owner in the test must hold with the new
/// one: a test that fails either way notices nothing. The noticing call takes
/// the changed arm, so the test checks the value the finding names.
fn noticing_assertion<'a>(
    test: &'a TestSummary,
    owner: &FunctionSummary,
    (reader, changed_arm): (&Reader, &Arm),
    (new, olds): (&MatchBody, &[MatchBody]),
    (index, syntax): (&RustIndex, &OwnerPinSyntax),
) -> Option<&'a OracleFact> {
    let mut noticing = None;
    for oracle in &test.assertions {
        if fails_a_plain_check(&oracle.text, owner, reader, new) {
            return None;
        }
        let Some((input, expected)) = reader.pinned_call(&oracle.text, owner, new) else {
            continue;
        };
        let taken = arm_for(new, &input)?;
        let now = taken.value.as_ref()?;
        if now.differs(&expected) {
            return None;
        }
        if noticing.is_none()
            && std::ptr::eq(taken, changed_arm)
            && now.is_read()
            && *now == expected
            && olds
                .iter()
                .all(|old| returned(old, &input).is_some_and(|before| before.differs(&expected)))
            && syntax.admits_tier_return_assertion(test, oracle, index)
        {
            noticing = Some(oracle);
        }
    }
    noticing
}

/// Whether `assert!(owner(..).is_none())` and its siblings, or an
/// `assert_ne!`, fails with the new body.
fn fails_a_plain_check(
    text: &str,
    owner: &FunctionSummary,
    reader: &Reader,
    new: &MatchBody,
) -> bool {
    let text = text.trim();
    let failed = || {
        if let Some(rest) = text.strip_prefix("assert_ne!") {
            let (input, unwanted) = reader.pinned_call(&format!("assert_eq!{rest}"), owner, new)?;
            return Some(*returned(new, &input)? == unwanted);
        }
        let arguments = text
            .strip_prefix("assert!(")?
            .trim_end_matches(';')
            .strip_suffix(')')?;
        let condition = split_top_level_arguments(arguments)?.into_iter().next()?;
        let condition = condition.trim();
        let (condition, holds) = match condition.strip_prefix('!') {
            Some(negated) => (negated, false),
            None => (condition, true),
        };
        let (call, method) = condition.rsplit_once('.')?;
        let wanted = match method.trim() {
            "is_some()" => "Some",
            "is_none()" => "None",
            "is_ok()" => "Ok",
            "is_err()" => "Err",
            _ => return None,
        };
        match returned(new, &Reader::input(call, owner, new)?)? {
            Value::Variant(variant, _) => Some((*variant == wanted) != holds),
            _ => None,
        }
    };
    failed().unwrap_or(false)
}

/// What the function returns for `input`.
fn returned<'a>(body: &'a MatchBody, input: &Value) -> Option<&'a Value> {
    arm_for(body, input)?.value.as_ref()
}

/// The first arm that takes `input`. No answer when an arm before it is not
/// read.
fn arm_for<'a>(body: &'a MatchBody, input: &Value) -> Option<&'a Arm> {
    for arm in &body.arms {
        let taken = match arm.takes.as_ref()? {
            Pattern::Any => true,
            Pattern::Literals(values) => values.contains(input),
        };
        if taken {
            return Some(arm);
        }
    }
    None
}

/// Reads literal values of some type.
struct Reader {
    /// The largest `<<` result the type surely holds. rustc rejects a literal
    /// `+`, `-` or `*` past the width, but `<<` drops bits.
    shift_limit: i128,
}

impl Reader {
    /// For patterns and arguments, whose integer type is not read here: a
    /// value every integer type holds.
    const INPUT: Self = Self { shift_limit: 127 };

    /// For values of the return type `declared`: the narrowest integer it
    /// names, when it names only std types.
    fn returning(declared: &str) -> Self {
        let shift_limit = declared
            .split(|character: char| !character.is_ascii_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(|word| match word {
                "i8" => i128::from(i8::MAX),
                "u8" => i128::from(u8::MAX),
                "i16" => i128::from(i16::MAX),
                "u16" => i128::from(u16::MAX),
                "i32" | "isize" => i128::from(i32::MAX),
                "u32" | "usize" => i128::from(u32::MAX),
                "i64" | "i128" => i128::from(i64::MAX),
                "u64" | "u128" => i128::from(u64::MAX),
                "Option" | "Result" | "str" | "String" | "static" | "char" | "bool" => i128::MAX,
                _ => Self::INPUT.shift_limit,
            })
            .min()
            .unwrap_or(Self::INPUT.shift_limit);
        Self { shift_limit }
    }

    fn match_body(&self, text: &str) -> Option<MatchBody> {
        let parse = parse_clean_source_file(text)?;
        let mut items = parse.tree().syntax().children().filter_map(ast::Item::cast);
        let (Some(ast::Item::Fn(function)), None) = (items.next(), items.next()) else {
            return None;
        };
        // A type parameter may take the name of a primitive.
        if function.generic_param_list().is_some() {
            return None;
        }
        let list = function.body()?.stmt_list()?;
        if list.statements().next().is_some() {
            return None;
        }
        let ast::Expr::MatchExpr(matched) = list.tail_expr()? else {
            return None;
        };
        let ast::Expr::PathExpr(scrutinee) = matched.expr()? else {
            return None;
        };
        let scrutinee = scrutinee.syntax().text().to_string();
        let mut parameters = Vec::new();
        for parameter in function.param_list()?.params() {
            let ast::Pat::IdentPat(name) = parameter.pat()? else {
                return None;
            };
            if name.pat().is_some() || name.ref_token().is_some() {
                return None;
            }
            let ty = parameter.ty()?.syntax().text().to_string();
            parameters.push((name.name()?.text().to_string(), ty));
        }
        let position = parameters.iter().position(|(name, _)| *name == scrutinee)?;
        Some(MatchBody {
            position,
            scrutinee: primitive_input(&parameters[position].1)?,
            parameters: parameters.len(),
            arms: matched
                .match_arm_list()?
                .arms()
                .map(|arm| self.arm(&arm))
                .collect::<Option<_>>()?,
        })
    }

    fn arm(&self, arm: &ast::MatchArm) -> Option<Arm> {
        let value = arm.expr()?;
        let plain = arm.guard().is_none() && arm.attrs().next().is_none();
        let range = arm.syntax().text_range();
        Some(Arm {
            takes: arm
                .pat()
                .filter(|_| plain)
                .and_then(|pattern| Self::INPUT.pattern(&pattern)),
            value: self.read(&value),
            text: value.syntax().text().to_string(),
            span: range.start().into()..range.end().into(),
        })
    }

    fn pattern(&self, pattern: &ast::Pat) -> Option<Pattern> {
        match pattern {
            ast::Pat::WildcardPat(_) => Some(Pattern::Any),
            ast::Pat::ParenPat(inner) => self.pattern(&inner.pat()?),
            ast::Pat::OrPat(alternatives) => {
                let mut values = Vec::new();
                for alternative in alternatives.pats() {
                    match self.pattern(&alternative)? {
                        Pattern::Any => return Some(Pattern::Any),
                        Pattern::Literals(literals) => values.extend(literals),
                    }
                }
                Some(Pattern::Literals(values))
            }
            ast::Pat::LiteralPat(_) => self
                .read(&expression(&pattern.syntax().text().to_string())?)
                .filter(Value::is_read)
                .map(|value| Pattern::Literals(vec![value])),
            _ => None,
        }
    }

    /// `assert_eq!(owner(<literals>), <value>)` in either order, as the
    /// scrutinee's input and the expected value.
    fn pinned_call(
        &self,
        text: &str,
        owner: &FunctionSummary,
        body: &MatchBody,
    ) -> Option<(Value, Value)> {
        if !text.trim_start().starts_with("assert_eq!") {
            return None;
        }
        let [left, right] = assertion_comparison_operands(text)?;
        let (input, expected) = match (
            Self::input(left, owner, body),
            Self::input(right, owner, body),
        ) {
            (Some(input), None) => (input, right),
            (None, Some(input)) => (input, left),
            _ => return None,
        };
        let expected = self.read(&expression(expected)?)?;
        expected.is_read().then_some((input, expected))
    }

    /// The scrutinee's literal in the call `owner(<literals>)`.
    fn input(call: &str, owner: &FunctionSummary, body: &MatchBody) -> Option<Value> {
        let ast::Expr::CallExpr(call) = expression(call)? else {
            return None;
        };
        if call.expr()?.syntax().text() != owner.name.as_str() {
            return None;
        }
        let arguments: Vec<Value> = call
            .arg_list()?
            .args()
            .map(|argument| Self::INPUT.read(&argument).filter(Value::is_read))
            .collect::<Option<_>>()?;
        (arguments.len() == body.parameters)
            .then(|| arguments.into_iter().nth(body.position))
            .flatten()
    }

    /// The value of an expression, `Unread` for one that surely yields some
    /// value of its place, and no answer for one that may leave the function.
    fn read(&self, expr: &ast::Expr) -> Option<Value> {
        let known = match expr {
            ast::Expr::Literal(literal) => read_literal(literal),
            ast::Expr::ParenExpr(inner) => return self.read(&inner.expr()?),
            ast::Expr::PrefixExpr(prefix) if prefix.op_kind() == Some(UnaryOp::Neg) => {
                match self.read(&prefix.expr()?)? {
                    Value::Int(value) => value.checked_neg().map(Value::Int),
                    _ => None,
                }
            }
            ast::Expr::BinExpr(binary) => {
                let operands = (self.read(&binary.lhs()?)?, self.read(&binary.rhs()?)?);
                match (operands, binary.op_kind()?) {
                    ((Value::Int(left), Value::Int(right)), BinaryOp::ArithOp(op)) => match op {
                        ArithOp::Add => left.checked_add(right),
                        ArithOp::Sub => left.checked_sub(right),
                        ArithOp::Mul => left.checked_mul(right),
                        ArithOp::Shl if left >= 0 => u32::try_from(right)
                            .ok()
                            .and_then(|bits| 1i128.checked_shl(bits))
                            .and_then(|factor| left.checked_mul(factor))
                            .filter(|value| *value <= self.shift_limit),
                        _ => None,
                    }
                    .map(Value::Int),
                    _ => None,
                }
            }
            ast::Expr::PathExpr(path) if path.syntax().text() == "None" => {
                Some(Value::Variant("None", None))
            }
            ast::Expr::CallExpr(call) => {
                let name = call.expr()?.syntax().text().to_string();
                let variant = ["Some", "Ok", "Err"]
                    .into_iter()
                    .find(|known| *known == name);
                match (
                    variant,
                    call.arg_list()?.args().collect::<Vec<_>>().as_slice(),
                ) {
                    (Some(variant), [payload]) => {
                        Some(Value::Variant(variant, Some(Box::new(self.read(payload)?))))
                    }
                    _ => None,
                }
            }
            ast::Expr::MethodCallExpr(call)
                if matches!(
                    call.name_ref()?.text().to_string().as_str(),
                    "to_string" | "to_owned"
                ) && call.arg_list()?.args().next().is_none() =>
            {
                match self.read(&call.receiver()?)? {
                    Value::Str(text) => Some(Value::Str(text)),
                    _ => None,
                }
            }
            _ => None,
        };
        match known {
            Some(value) => Some(value),
            None => (!may_leave(expr)).then_some(Value::Unread),
        }
    }
}

/// The name of the primitive a literal input has at a parameter of type `ty`.
fn primitive_input(ty: &str) -> Option<String> {
    const VALUES: [&str; 14] = [
        "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
        "char", "bool",
    ];
    if let Some(referenced) = ty.strip_prefix('&') {
        let name = referenced.trim_start_matches("'static").trim();
        return (name == "str").then(|| name.to_string());
    }
    VALUES.contains(&ty).then(|| ty.to_string())
}

fn expression(text: &str) -> Option<ast::Expr> {
    let parse = parse_clean_source_file(&format!("const X: () = {{ {} }};", text.trim()))?;
    let item = parse
        .tree()
        .syntax()
        .children()
        .find_map(ast::Const::cast)?;
    let ast::Expr::BlockExpr(block) = item.body()? else {
        return None;
    };
    let list = block.stmt_list()?;
    if list.statements().next().is_some() {
        return None;
    }
    list.tail_expr()
}

fn read_literal(literal: &ast::Literal) -> Option<Value> {
    match literal.kind() {
        LiteralKind::IntNumber(number) => i128::try_from(number.value().ok()?)
            .ok()
            .filter(|_| {
                number
                    .suffix()
                    .is_none_or(|suffix| !suffix.starts_with('f'))
            })
            .map(Value::Int),
        LiteralKind::Bool(value) => Some(Value::Bool(value)),
        LiteralKind::Char(value) => value.value().ok().map(Value::Char),
        LiteralKind::String(value) => value.value().ok().map(|text| Value::Str(text.into_owned())),
        _ => None,
    }
}

/// Whether evaluating `expr` may end the function some other way, so that an
/// `Ok(..)` around it is not what the function returns.
fn may_leave(expr: &ast::Expr) -> bool {
    expr.syntax().descendants().any(|node| {
        if let Some(call) = ast::MacroCall::cast(node.clone()) {
            let name = call.path().map(|path| path.syntax().text().to_string());
            let tokens = mask_comments_and_strings(&call.syntax().text().to_string());
            return name.as_deref() != Some("format")
                || tokens.contains('?')
                || tokens.contains("return");
        }
        ast::TryExpr::can_cast(node.kind())
            || ast::ReturnExpr::can_cast(node.kind())
            || ast::BreakExpr::can_cast(node.kind())
            || ast::ContinueExpr::can_cast(node.kind())
    })
}
