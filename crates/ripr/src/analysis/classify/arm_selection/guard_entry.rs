//! Whether a related test's owner call enters the `if` that encloses a
//! changed side effect (RIPR-SPEC-0263, #7132).
//!
//! A guarded `v.push(x)` runs only for inputs that make its `if` condition
//! true. When every related test calls the owner with a literal that makes
//! the condition false, no mutant of the push executes under the tests, so
//! an assertion over the collection cannot reveal it, however exactly it
//! pins the collection.
//!
//! The reading is deliberately narrow and fails closed. The condition must
//! be one comparison between an immutable owner parameter and an integer
//! bound (`x > 10`, `10 <= x`), the `if` must be the innermost block
//! around the changed line, and nothing before it in the owner may rebind
//! or reassign the parameter or loop back to it. The bound is an integer
//! literal, or an upper-case name the caller resolves to the one
//! file-level `const` of that name in the indexed files (#7964). Every
//! value must fit the parameter's primitive integer type. Each call must pass an integer literal at the
//! parameter's position, or a test-local name bound once by an immutable
//! `let name = <integer literal>;` and used only as owner-call arguments.
//! The owner must not name itself past its signature (recursion can enter
//! the guard with a value no test passes), and the changed line must hold
//! no brace of its own. Any other shape is unknown, and unknown never names
//! the guard.
//!
//! The repo seam view reads the same guard for a seam inside an `if` block
//! (#18636) through [`GuardEntry::establish_enclosing_branch`]: there the
//! block may also be the plain `else` of a one-comparison `if`, and the
//! parameter may be an `f32`/`f64` compared with a float literal. Both
//! widenings stay out of the changed-side-effect reading above, which names a
//! missing discriminator; the seam view only moves activation to unknown.

use super::{
    function_parameters, integer_value, is_identifier, line_starts_of, owner_calls_in,
    parameter_declaration, parameter_name, whole_word_offsets,
};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::rust_index::{FunctionSummary, TestSummary};
use crate::domain::Probe;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Comparison {
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Equal,
    NotEqual,
}

impl Comparison {
    /// The comparison read with its operands swapped: `10 < x` is `x > 10`.
    fn flipped(self) -> Self {
        match self {
            Comparison::Less => Comparison::Greater,
            Comparison::LessEqual => Comparison::GreaterEqual,
            Comparison::Greater => Comparison::Less,
            Comparison::GreaterEqual => Comparison::LessEqual,
            Comparison::Equal | Comparison::NotEqual => self,
        }
    }

    /// The comparison that holds exactly when this one does not, for a
    /// value that is not NaN (no literal is): the `else` of `if x > 10` runs
    /// when `x <= 10`.
    fn negated(self) -> Self {
        match self {
            Comparison::Less => Comparison::GreaterEqual,
            Comparison::LessEqual => Comparison::Greater,
            Comparison::Greater => Comparison::LessEqual,
            Comparison::GreaterEqual => Comparison::Less,
            Comparison::Equal => Comparison::NotEqual,
            Comparison::NotEqual => Comparison::Equal,
        }
    }

    fn holds<T: PartialOrd>(self, value: T, bound: T) -> bool {
        match self {
            Comparison::Less => value < bound,
            Comparison::LessEqual => value <= bound,
            Comparison::Greater => value > bound,
            Comparison::GreaterEqual => value >= bound,
            Comparison::Equal => value == bound,
            Comparison::NotEqual => value != bound,
        }
    }
}

/// The guard around a changed side effect, read as `<parameter> <op>
/// <bound>`, and how a related test's owner call passes that parameter.
#[derive(Clone, Debug)]
pub(in crate::analysis) struct GuardEntry {
    owner: String,
    method: bool,
    local_roots: Vec<String>,
    parameter: String,
    index: usize,
    comparison: Comparison,
    domain: Domain,
    condition: String,
    branch: Branch,
}

/// Which block of the `if` holds the guarded line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Branch {
    /// The block right after the condition: it runs when the condition holds.
    Then,
    /// The plain `else` block of an `if` that is not itself an `else if`: it
    /// runs when the condition does not hold. Only the seam view reads it.
    Else,
    /// The code after an `if` whose block always returns, in the same block
    /// as that `if` (#18657): it runs only when the condition does not hold.
    /// Only the seam view reads it.
    AfterReturn,
}

/// The guarded parameter's value type and the bound in it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Domain {
    /// A primitive integer type: the values it holds and the bound.
    Integer { bound: i128, range: (i128, i128) },
    /// `f64`, or `f32` when `single`: the bound as the compiler rounds the
    /// literal. Only the seam view reads it.
    Float { bound: f64, single: bool },
}

impl Domain {
    /// Whether the literal `text` enters a guard of `comparison` in this
    /// domain, or `None` when it is not a literal of this type or (for an
    /// integer) falls outside the type: a value that wraps at runtime makes
    /// the comparison unread, not provably false.
    fn enters(self, comparison: Comparison, text: &str) -> Option<bool> {
        match self {
            Domain::Integer { bound, range } => {
                let value = integer_value(text)?;
                fits(value, range).then(|| comparison.holds(value, bound))
            }
            Domain::Float { bound, single } => {
                Some(comparison.holds(float_value(text, single)?, bound))
            }
        }
    }
}

/// How [`GuardEntry::read`] reads its guard: where the rebinding prelude
/// starts, which block the changed line sits in, and whether a float bound
/// is read.
struct GuardForm {
    from_body_brace: bool,
    branch: Branch,
    floats: bool,
}

impl GuardEntry {
    /// The guard of the probe's line, or `None` when the innermost block
    /// around it is not an `if` this module can read (see the module
    /// documentation for the accepted shape). A named bound (`x > LIMIT`)
    /// is read only when `resolve_bound` returns its integer value.
    pub(in crate::analysis) fn establish(
        probe: &Probe,
        owner: &FunctionSummary,
        resolve_bound: impl FnOnce(&str) -> Option<i128>,
    ) -> Option<Self> {
        Self::establish_from(probe, owner, resolve_bound, false)
    }

    /// [`GuardEntry::establish`], with the rebinding prelude starting after
    /// the body's opening `{` (`from_body_brace`) instead of after the
    /// signature's first line, so a multi-line signature is not scanned as
    /// body statements. Only the exit reading (#18663) asks for it.
    fn establish_from(
        probe: &Probe,
        owner: &FunctionSummary,
        resolve_bound: impl FnOnce(&str) -> Option<i128>,
        from_body_brace: bool,
    ) -> Option<Self> {
        let (condition, guard_line_offset) = Self::enclosing_condition(probe, owner)?;
        Self::read(
            probe,
            owner,
            condition.as_str(),
            guard_line_offset,
            resolve_bound,
            GuardForm {
                from_body_brace,
                branch: Branch::Then,
                floats: false,
            },
        )
    }

    /// The repo seam view's guard (#18636): the `if` whose block is the
    /// innermost block around the probe's line, read as
    /// [`GuardEntry::establish`] reads it, where the block may also be the
    /// plain `else` of that `if` (the comparison is then read negated) and
    /// the parameter may be an `f32`/`f64` compared with a float literal.
    /// An `else` whose `if` is itself an `else if`, or an `else if` chain's
    /// final `else`, is unread: earlier conditions decide it too.
    pub(in crate::analysis) fn establish_enclosing_branch(
        probe: &Probe,
        owner: &FunctionSummary,
        resolve_bound: impl FnOnce(&str) -> Option<i128>,
    ) -> Option<Self> {
        let (condition, guard_line_offset, branch) = Self::enclosing_branch(probe, owner)?;
        Self::read(
            probe,
            owner,
            condition.as_str(),
            guard_line_offset,
            resolve_bound,
            GuardForm {
                from_body_brace: false,
                branch,
                floats: true,
            },
        )
    }

    /// The repo seam view's early-return guard (#18657): the closest `if`
    /// before the probe's line, at the top level of the innermost block
    /// around that line, whose block holds no nested block and ends in a
    /// `return` statement. The line runs only when that condition does not
    /// hold, so the comparison is read negated, as for a plain `else`. The
    /// `if` must start a statement (not an `else if`, not a `let` value).
    /// Every other reading of [`GuardEntry::establish_enclosing_branch`]
    /// still holds.
    pub(in crate::analysis) fn establish_after_early_return(
        probe: &Probe,
        owner: &FunctionSummary,
        resolve_bound: impl FnOnce(&str) -> Option<i128>,
    ) -> Option<Self> {
        let (masked, brace) = Self::innermost_block(probe, owner)?;
        let relative = probe.location.line.checked_sub(owner.start_line)?;
        let line_offset = masked
            .split_inclusive('\n')
            .take(relative)
            .map(str::len)
            .sum::<usize>();
        let (brace, (condition, keyword)) =
            early_return_before(&masked, brace, line_offset, owner)?;
        Self::read(
            probe,
            owner,
            condition.as_str(),
            brace + 1 + keyword,
            resolve_bound,
            GuardForm {
                from_body_brace: false,
                branch: Branch::AfterReturn,
                floats: true,
            },
        )
    }

    /// The guard a pure insertion itself introduces: a predicate probe whose
    /// changed line is the inserted `if` (#12414). The probe's expression is
    /// the inserted condition, so the enclosing-`if` scan of
    /// [`GuardEntry::establish`] — which refuses a changed line that itself
    /// carries braces — does not apply. Every other reading still holds: the
    /// condition must be one comparison between an immutable integer owner
    /// parameter and an integer bound, the owner must not name itself past
    /// its signature, and nothing before the inserted line may rebind the
    /// parameter.
    pub(in crate::analysis) fn establish_inserted_predicate(
        probe: &Probe,
        owner: &FunctionSummary,
        resolve_bound: impl FnOnce(&str) -> Option<i128>,
    ) -> Option<Self> {
        if probe.before.is_some() {
            return None;
        }
        // The inserted line itself must spell the guard: an `if` at the
        // line's start. A pure insertion of a bare comparison (`amount > 10`
        // as a new tail expression) is not a guard, so it keeps the
        // boundary reading (#12414).
        let relative = probe.location.line.checked_sub(owner.start_line)?;
        let masked = mask_comments_and_strings(&owner.body);
        let line_offset = masked
            .split_inclusive('\n')
            .take(relative)
            .map(str::len)
            .sum::<usize>();
        let probe_line = masked
            .get(line_offset..)?
            .lines()
            .next()
            .unwrap_or_default();
        if !probe_line.trim_start().starts_with("if ") {
            return None;
        }
        Self::read(
            probe,
            owner,
            probe.expression.trim(),
            line_offset,
            resolve_bound,
            GuardForm {
                from_body_brace: false,
                branch: Branch::Then,
                floats: false,
            },
        )
    }

    /// The masked owner body and the offset of the innermost `{` still open
    /// at the start of the probe's line: the eligibility rule both enclosing
    /// readings share. `None` when the line is outside the body or holds a
    /// brace of its own (`} else { small(v); }`, `if y { v.push(x) }`): the
    /// line then opens or closes a block the scan does not see.
    fn innermost_block(probe: &Probe, owner: &FunctionSummary) -> Option<(String, usize)> {
        let relative = probe.location.line.checked_sub(owner.start_line)?;
        let masked = mask_comments_and_strings(&owner.body);
        let line_offset = masked
            .split_inclusive('\n')
            .take(relative)
            .map(str::len)
            .sum::<usize>();
        if line_offset == 0 || line_offset > masked.len() {
            return None;
        }
        let probe_line = masked
            .get(line_offset..)?
            .lines()
            .next()
            .unwrap_or_default();
        if probe_line.contains(['{', '}']) {
            return None;
        }
        let brace = innermost_open_brace(masked.get(..line_offset)?)?;
        Some((masked, brace))
    }

    /// The condition of the innermost `if` enclosing the probe's line, when
    /// that block is one this module reads.
    fn enclosing_condition(probe: &Probe, owner: &FunctionSummary) -> Option<(String, usize)> {
        let (masked, brace) = Self::innermost_block(probe, owner)?;
        if_condition_opening(masked.get(..brace)?)
    }

    /// [`GuardEntry::enclosing_condition`] for the seam view: the innermost
    /// block may also be the plain `else` of a one-condition `if`.
    fn enclosing_branch(probe: &Probe, owner: &FunctionSummary) -> Option<(String, usize, Branch)> {
        let (masked, brace) = Self::innermost_block(probe, owner)?;
        let head = masked.get(..brace)?.trim_end();
        let Some(rest) = head.strip_suffix("else") else {
            let (condition, offset) = if_condition_opening(head)?;
            return Some((condition, offset, Branch::Then));
        };
        // `} else {`: the block before the `else` must be the `if`'s own
        // block, and that `if` must not be an `else if` (an earlier
        // condition also decides whether this `else` runs).
        if rest.ends_with(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_') {
            return None;
        }
        let rest = rest.trim_end();
        let close = rest.len().checked_sub(1)?;
        if !rest.ends_with('}') {
            return None;
        }
        let open = matching_open_brace(rest, close)?;
        let then_head = rest.get(..open)?;
        let (condition, offset) = if_condition_opening(then_head)?;
        let keyword = *whole_word_offsets(then_head, "if").last()?;
        if then_head[..keyword].trim_end().ends_with("else") {
            return None;
        }
        Some((condition, offset, Branch::Else))
    }

    /// The guard whose condition is `condition`, for the changed line of
    /// `probe` in `owner`: the shared reading of [`GuardEntry::establish`]
    /// and [`GuardEntry::establish_inserted_predicate`].
    fn read(
        probe: &Probe,
        owner: &FunctionSummary,
        condition: &str,
        guard_line_offset: usize,
        resolve_bound: impl FnOnce(&str) -> Option<i128>,
        form: GuardForm,
    ) -> Option<Self> {
        let GuardForm {
            from_body_brace,
            branch,
            floats,
        } = form;
        if owner.name.is_empty() {
            return None;
        }
        let masked = mask_comments_and_strings(&owner.body);
        // An owner that names itself past its signature may call itself
        // (`walk(v, depth + 1)`), and a recursive call can enter the guard
        // with a value no test passes.
        if whole_word_offsets(&masked, &owner.name).len() > 1 {
            return None;
        }
        if condition.is_empty() || condition.contains(['{', '}', ';']) || condition.contains("=>") {
            return None;
        }
        let (parameter, comparison, bound) = parameter_comparison(condition)?;
        let parameters = function_parameters(owner);
        let index = parameters
            .iter()
            .position(|declared| parameter_name(declared) == parameter)?;
        let declared = parameter_declaration(owner, &parameter)?;
        let body_start = if from_body_brace {
            masked.find('{')? + 1
        } else {
            masked.find('\n')? + 1
        };
        let relative = probe.location.line.checked_sub(owner.start_line)?;
        let line_offset = masked
            .split_inclusive('\n')
            .take(relative)
            .map(str::len)
            .sum::<usize>();
        if line_offset == 0 || line_offset > masked.len() {
            return None;
        }
        // Nothing before the guard may rebind the parameter: the prelude
        // ends at the guard's `if` keyword (or, for an inserted predicate,
        // its line start), so the condition itself (which mentions the
        // parameter by design) is never scanned as a rebinding.
        let prelude = masked.get(body_start..guard_line_offset)?;
        if declared.mutable || may_rebind_before(prelude, &parameter) {
            return None;
        }
        // Every value is judged in the parameter's own integer type: with
        // `overflowing_literals` allowed, `260` passed as a `u8` wraps to 4
        // at runtime, so a value outside the type's range is unread.
        if declared.qualified {
            return None;
        }
        let type_name = declared.type_name.as_deref()?;
        let float_type = match type_name {
            "f64" if floats => Some(false),
            "f32" if floats => Some(true),
            _ => None,
        };
        if let Some(single) = float_type {
            // A float guard reads only a float literal bound: a named bound
            // or an integer literal (which does not type-check against a
            // float) is unread.
            let Bound::Float(text) = bound else {
                return None;
            };
            let domain = Domain::Float {
                bound: float_value(&text, single)?,
                single,
            };
            return Some(Self::built(
                owner, parameter, index, comparison, domain, condition, branch,
            ));
        }
        let range = integer_range(type_name)?;
        let bound = match bound {
            Bound::Literal(value) => value,
            Bound::Float(_) => return None,
            Bound::Named(name) => {
                // The guard must be the owner's only mention of the name: a
                // parameter, local `let` or nested `const` of that name
                // would shadow the item the caller resolves.
                // A `use` in the owner's body (`use std::u8::*;`) may bind
                // the name closer than the file-level item.
                if whole_word_offsets(&masked, &name).len() != 1
                    || !whole_word_offsets(&masked, "use").is_empty()
                {
                    return None;
                }
                resolve_bound(&name)?
            }
        };
        if !fits(bound, range) {
            return None;
        }
        Some(Self::built(
            owner,
            parameter,
            index,
            comparison,
            Domain::Integer { bound, range },
            condition,
            branch,
        ))
    }

    fn built(
        owner: &FunctionSummary,
        parameter: String,
        index: usize,
        comparison: Comparison,
        domain: Domain,
        condition: &str,
        branch: Branch,
    ) -> Self {
        let method = owner.item.has_self_param || super::owner_has_self_parameter(owner);
        let mut local_roots = ["crate", "self", "super", "Self"]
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
            local_roots.push(type_name.to_string());
        }
        // The `else` block runs exactly when the condition does not hold.
        let comparison = match branch {
            Branch::Then => comparison,
            Branch::Else | Branch::AfterReturn => comparison.negated(),
        };
        Self {
            owner: owner.name.clone(),
            method,
            local_roots,
            parameter,
            index,
            comparison,
            domain,
            condition: condition.split_whitespace().collect::<Vec<_>>().join(" "),
            branch,
        }
    }

    /// The guard of a changed unconditional exit (#18663): `return Err(..);`
    /// as the first and only statement of an `if <parameter> <op> <integer>`
    /// block that is itself the first statement of the owner's body (nothing
    /// but whitespace and comments precedes it). An input that makes the
    /// condition true then
    /// provably runs this exact line and returns its value, so a pin that
    /// passes on the old line observed the old line's value. Any other shape
    /// is unread. `old_line` is the whole removed line.
    pub(in crate::analysis) fn establish_exit(
        probe: &Probe,
        owner: &FunctionSummary,
        old_line: &str,
        resolve_bound: impl FnOnce(&str) -> Option<i128>,
    ) -> Option<Self> {
        let masked = mask_comments_and_strings(&owner.body);
        // The owner's body opens at the first `{` of its masked text (a brace
        // in the signature only makes the later checks refuse).
        let open = masked.find('{')?;
        let signature = masked.get(..open)?;
        if !whole_word_offsets(signature, "async").is_empty()
            || !whole_word_offsets(signature, "unsafe").is_empty()
        {
            return None;
        }
        let relative = probe.location.line.checked_sub(owner.start_line)?;
        let line_offset = masked
            .split_inclusive('\n')
            .take(relative)
            .map(str::len)
            .sum::<usize>();
        let line_end = masked
            .get(line_offset..)?
            .find('\n')
            .map_or(masked.len(), |newline| line_offset + newline);
        if !is_plain_err_return(masked.get(line_offset..line_end)?)
            || !is_plain_err_return(&mask_comments_and_strings(old_line))
        {
            return None;
        }
        let before = masked.get(..line_offset)?;
        let brace = innermost_open_brace(before)?;
        // The exit is the first statement of its block.
        if !before.get(brace + 1..)?.trim().is_empty() {
            return None;
        }
        let head = before.get(..brace)?;
        let keyword = *whole_word_offsets(head, "if").last()?;
        // The `if` is the first statement of the owner's body: between the
        // body's opening `{` and the `if` there is only whitespace and
        // (masked) comments, however the lines break. Any earlier statement,
        // even a harmless one, could rebind the parameter or leave the owner
        // (panic, abort, `?`, `return`) before the guard, so none is read.
        if !masked.get(open + 1..keyword)?.trim().is_empty() {
            return None;
        }
        Self::establish_from(probe, owner, resolve_bound, true)
    }

    /// Whether every owner call in `test` is a readable direct call whose
    /// integer literal (or once-bound `let`) input makes the guard true. One
    /// call that misses, wraps or cannot be read refuses.
    pub(in crate::analysis) fn enters_on_every_call(&self, test: &TestSummary) -> bool {
        // #18636 added the `else` block and float guards for the seam view;
        // this reading stays on the integer `if` block it was reviewed for.
        if self.branch != Branch::Then || !matches!(self.domain, Domain::Integer { .. }) {
            return false;
        }
        let masked = mask_comments_and_strings(&test.body);
        let mentions = whole_word_offsets(&masked, &self.owner);
        if mentions.is_empty() {
            return false;
        }
        let mut named_arguments = std::collections::BTreeMap::<&str, usize>::new();
        let mut calls_read = 0usize;
        for line_start in line_starts_of(&test.body, &mentions) {
            let line_end = test.body[line_start..]
                .find('\n')
                .map_or(test.body.len(), |offset| line_start + offset);
            let line = &test.body[line_start..line_end];
            let calls = owner_calls_in(line, &self.owner, self.method, &self.local_roots, None);
            let line_mentions = mentions
                .iter()
                .filter(|offset| (line_start..line_end).contains(*offset))
                .count();
            if calls.len() != line_mentions {
                return false;
            }
            for call in calls {
                let Some(input) = call
                    .arguments
                    .get(self.index)
                    .map(|argument| argument.trim())
                else {
                    return false;
                };
                let enters = match self.domain.enters(self.comparison, input) {
                    Some(enters) => enters,
                    None => match let_bound_literal(test, &masked, input)
                        .and_then(|literal| self.domain.enters(self.comparison, literal))
                    {
                        Some(enters) => {
                            *named_arguments.entry(input).or_default() += 1;
                            enters
                        }
                        None => return false,
                    },
                };
                if !enters {
                    return false;
                }
                calls_read += 1;
            }
        }
        calls_read > 0
            && named_arguments
                .into_iter()
                .all(|(name, arguments)| whole_word_offsets(&masked, name).len() == arguments + 1)
    }

    /// The guard's condition as written, whitespace collapsed.
    pub(in crate::analysis) fn condition(&self) -> &str {
        &self.condition
    }

    /// The guarded block as a reader names it: `if <condition>`, or `else`
    /// of `if <condition>`.
    pub(in crate::analysis) fn block(&self) -> String {
        match self.branch {
            Branch::Then => format!("if {}", self.condition),
            Branch::Else => format!("else of if {}", self.condition),
            Branch::AfterReturn => format!("if {}", self.condition),
        }
    }

    /// Whether the guarded line follows an early-returning `if` rather than
    /// sitting inside one of its blocks (#18657).
    pub(in crate::analysis) fn follows_early_return(&self) -> bool {
        self.branch == Branch::AfterReturn
    }

    /// The guard's integer bound: the literal the condition spells, or the
    /// value its named constant resolved to. `None` for a float guard.
    pub(in crate::analysis) fn integer_bound(&self) -> Option<i128> {
        match self.domain {
            Domain::Integer { bound, .. } => Some(bound),
            Domain::Float { .. } => None,
        }
    }

    /// Every value the test passes the guarded parameter, with its spelling,
    /// when each mention of the owner in the test is a direct call whose
    /// argument for that parameter is an integer literal of the parameter's
    /// type (or a name the test binds once to one and uses nowhere else).
    /// `None` for a float guard, a test that does not name the owner, and
    /// any mention or argument outside that shape: the same reading as
    /// [`GuardEntry::evidence_for`], kept for every call instead of stopping
    /// at the first that enters (#20535).
    pub(in crate::analysis) fn integer_inputs(
        &self,
        test: &TestSummary,
    ) -> Option<Vec<(i128, String)>> {
        let Domain::Integer { range, .. } = self.domain else {
            return None;
        };
        let masked = mask_comments_and_strings(&test.body);
        let mentions = whole_word_offsets(&masked, &self.owner);
        if mentions.is_empty() {
            return None;
        }
        let mut inputs = Vec::new();
        let mut named_arguments = std::collections::BTreeMap::<&str, usize>::new();
        for line_start in line_starts_of(&test.body, &mentions) {
            let line_end = test.body[line_start..]
                .find('\n')
                .map_or(test.body.len(), |offset| line_start + offset);
            let line = &test.body[line_start..line_end];
            let calls = owner_calls_in(line, &self.owner, self.method, &self.local_roots, None);
            let line_mentions = mentions
                .iter()
                .filter(|offset| (line_start..line_end).contains(*offset))
                .count();
            if calls.len() != line_mentions {
                return None;
            }
            for call in calls {
                let input = call.arguments.get(self.index)?.trim();
                let in_type = |text: &str| integer_value(text).filter(|value| fits(*value, range));
                match in_type(input) {
                    Some(value) => inputs.push((value, input.to_string())),
                    None => {
                        let literal = let_bound_literal(test, &masked, input)?;
                        inputs.push((in_type(literal)?, format!("{input} = {literal}")));
                        *named_arguments.entry(input).or_default() += 1;
                    }
                }
            }
        }
        named_arguments
            .into_iter()
            .all(|(name, arguments)| whole_word_offsets(&masked, name).len() == arguments + 1)
            .then_some(inputs)
    }

    /// The guarded parameter's name.
    pub(in crate::analysis) fn parameter(&self) -> &str {
        &self.parameter
    }

    /// The literal inputs the test passes, when the test calls the owner
    /// and every call provably leaves the guard false. `None` when the test
    /// does not name the owner, some mention is not a readable direct call,
    /// some input is not an integer literal, or some input enters the guard.
    pub(in crate::analysis) fn unentered_inputs(&self, test: &TestSummary) -> Option<Vec<String>> {
        match self.evidence_for(test) {
            GuardEntryEvidence::Unentered(inputs) => Some(inputs),
            GuardEntryEvidence::Enters | GuardEntryEvidence::Unreadable => None,
        }
    }

    /// What the test's owner calls prove about entering the guard: the
    /// three-way reading behind [`GuardEntry::unentered_inputs`] (#12414),
    /// which keeps "a readable call enters" distinct from "the calls cannot
    /// be read" so a caller can keep its previous path when the evidence is
    /// merely unread.
    pub(in crate::analysis) fn evidence_for(&self, test: &TestSummary) -> GuardEntryEvidence {
        let masked = mask_comments_and_strings(&test.body);
        let mentions = whole_word_offsets(&masked, &self.owner);
        if mentions.is_empty() {
            return GuardEntryEvidence::Unreadable;
        }
        let mut inputs = Vec::new();
        let mut named_arguments = std::collections::BTreeMap::<&str, usize>::new();
        for line_start in line_starts_of(&test.body, &mentions) {
            let line_end = test.body[line_start..]
                .find('\n')
                .map_or(test.body.len(), |offset| line_start + offset);
            let line = &test.body[line_start..line_end];
            let calls = owner_calls_in(line, &self.owner, self.method, &self.local_roots, None);
            let line_mentions = mentions
                .iter()
                .filter(|offset| (line_start..line_end).contains(*offset))
                .count();
            if calls.len() != line_mentions {
                return GuardEntryEvidence::Unreadable;
            }
            for call in calls {
                let input = match call.arguments.get(self.index) {
                    Some(argument) => argument.trim(),
                    None => return GuardEntryEvidence::Unreadable,
                };
                let (enters, shown) = match self.domain.enters(self.comparison, input) {
                    Some(enters) => (enters, input.to_string()),
                    None => match let_bound_literal(test, &masked, input).and_then(|literal| {
                        Some((self.domain.enters(self.comparison, literal)?, literal))
                    }) {
                        Some((enters, literal)) => {
                            *named_arguments.entry(input).or_default() += 1;
                            (enters, format!("{input} = {literal}"))
                        }
                        // Not a literal of the parameter's type, or a value
                        // outside an integer type (it wraps at runtime): the
                        // comparison is unread, not provably false.
                        None => return GuardEntryEvidence::Unreadable,
                    },
                };
                if enters {
                    return GuardEntryEvidence::Enters;
                }
                inputs.push(shown);
            }
        }
        // A let-bound name is read only when its `let` and these owner-call
        // arguments are its only mentions: any other use may rebind it in a
        // pattern, closure parameter or shadowing block.
        for (name, arguments) in named_arguments {
            if whole_word_offsets(&masked, name).len() != arguments + 1 {
                return GuardEntryEvidence::Unreadable;
            }
        }
        GuardEntryEvidence::Unentered(inputs)
    }
}

/// Whether `line` is exactly one `return Err(..);` statement: it opens no
/// block and holds no other statement, so running the line returns.
fn is_plain_err_return(line: &str) -> bool {
    let line = line.trim();
    line.strip_prefix("return Err(")
        .and_then(|rest| rest.strip_suffix(");"))
        .is_some_and(|inner| !inner.contains([';', '{', '}', '?']))
}

/// What one related test's owner calls prove about entering the guard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis) enum GuardEntryEvidence {
    /// Every call passes an input that provably leaves the guard false; the
    /// shown input values never run the guarded line.
    Unentered(Vec<String>),
    /// Some readable call input enters the guard: an activating input exists.
    Enters,
    /// Some mention is not a readable direct call with a literal (or
    /// let-bound integer) input, or no owner call was read at all.
    Unreadable,
}

/// The literal text `name` holds when the test binds it exactly once, before any
/// other mention, with an immutable `let name = <integer literal>;` (an
/// optional plain type annotation allowed) as a statement of the test's own
/// body block. A test with a nested `fn` refuses: an item there resolves
/// `name` without the local. The caller checks the binding's other
/// mentions are all read owner-call arguments.
fn let_bound_literal<'m>(test: &TestSummary, masked: &'m str, name: &str) -> Option<&'m str> {
    if !is_identifier(name) || !test.nested_fn_names.is_empty() {
        return None;
    }
    let first = *whole_word_offsets(masked, name).first()?;
    let before = masked.get(..first)?;
    let statement = before.trim_end().strip_suffix("let")?;
    // `let` must begin a statement of the test's own block: the text before
    // it ends a statement or opens that block, at brace depth one.
    if !statement.trim_end().ends_with([';', '{', '}']) {
        return None;
    }
    let depth = before.matches('{').count();
    if depth.checked_sub(before.matches('}').count())? != 1 {
        return None;
    }
    let rest = masked.get(first + name.len()..)?;
    let declaration = rest.get(..rest.find(';')?)?.trim();
    let value = match declaration.strip_prefix(':') {
        Some(typed) => {
            let (ty, value) = typed.split_once('=')?;
            if !is_identifier(ty.trim()) {
                return None;
            }
            value
        }
        None => declaration.strip_prefix('=')?,
    };
    // `==` after the name would be a comparison, not a binding.
    if value.starts_with('=') {
        return None;
    }
    Some(value.trim())
}

/// The value of a float literal (`0.5`, `-2.5e3`, `1_000.0`, `0.2_f64`) as
/// the compiler rounds it for an `f64`, or for an `f32` when `single`. A
/// suffix of the other float type, any other spelling, or a value that is
/// not finite is `None`.
fn float_value(text: &str, single: bool) -> Option<f64> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, text),
    };
    let digits = match (digits.strip_suffix("f32"), digits.strip_suffix("f64")) {
        (Some(rest), _) if single => rest,
        (_, Some(rest)) if !single => rest,
        (Some(_), _) | (_, Some(_)) => return None,
        (None, None) => digits,
    };
    let cleaned = digits.replace('_', "");
    if !cleaned.starts_with(|ch: char| ch.is_ascii_digit())
        || !cleaned
            .chars()
            .all(|ch| ch.is_ascii_digit() || matches!(ch, '.' | 'e' | 'E' | '+' | '-'))
    {
        return None;
    }
    let value = if single {
        f64::from(cleaned.parse::<f32>().ok()?)
    } else {
        cleaned.parse::<f64>().ok()?
    };
    value
        .is_finite()
        .then_some(if negative { -value } else { value })
}

/// Whether `text` is a float literal of either float type.
fn is_float_literal(text: &str) -> bool {
    float_value(text, false).is_some() || float_value(text, true).is_some()
}

/// The condition of the `if` that opens the block whose `{` ends `head`,
/// and the offset of its `if` keyword: the rebinding prelude ends there, so
/// the condition, which mentions the parameter by design, is never scanned
/// as a rebinding (#12414 regression guard), while a statement before the
/// `if` on its own line (`let x = 9; if x > 5 {`) still is (#18656 review).
/// A `let x = if x > 5 {` therefore reads as a rebinding and is refused,
/// which keeps the previous reading. `None` when the text between the last
/// `if` and the brace holds a statement end, a block or an arm arrow: it
/// belongs to something else.
fn if_condition_opening(head: &str) -> Option<(String, usize)> {
    let keyword = *whole_word_offsets(head, "if").last()?;
    let condition = head.get(keyword + "if".len()..)?.trim();
    if condition.is_empty() || condition.contains(['{', '}', ';']) || condition.contains("=>") {
        return None;
    }
    Some((condition.to_string(), keyword))
}

/// The closest early-return guard that every path to the line at
/// `line_offset` passes: [`closest_early_return`] in the block opened at
/// `brace` (the innermost block around the line), and, when that block
/// holds none, in each block around it in turn, up to the statement that
/// opens the block below (#22696). Returns the offset of the block's `{`
/// with the guard.
///
/// A guard is a statement of its block, so the rest of that block (nested
/// branches, loops, `match` arms and closures written after it included)
/// runs only once its condition was false. A nested `fn` is the exception:
/// an item is callable from before the guard, so an owner that holds one is
/// read in the innermost block only, as before.
fn early_return_before(
    masked: &str,
    brace: usize,
    line_offset: usize,
    owner: &FunctionSummary,
) -> Option<(usize, (String, usize))> {
    let (mut brace, mut end) = (brace, line_offset);
    loop {
        if let Some(found) = closest_early_return(masked.get(brace + 1..end)?) {
            return Some((brace, found));
        }
        // The owner's own `fn` is the one mention a body without a nested
        // item (or a `fn(..)` pointer type, refused with it) holds.
        if !owner.nested_fn_names.is_empty() || whole_word_offsets(masked, "fn").len() > 1 {
            return None;
        }
        end = brace;
        brace = innermost_open_brace(masked.get(..end)?)?;
    }
}

/// The condition and `if` keyword offset of the closest top-level statement
/// `if <condition> { ...; return ...; }` in `segment` (the masked text of a
/// block from its `{` to the probe's line), #18657. Only a top-level `}`
/// (outside any parenthesis, bracket or nested block) closes a candidate;
/// its block must hold no brace and its last statement must be a `return`,
/// and its `if` must start a statement. A closer candidate that does not
/// qualify is skipped: an earlier early return the calls all take still
/// leaves the line unrun.
fn closest_early_return(segment: &str) -> Option<(String, usize)> {
    let bytes = segment.as_bytes();
    let mut depth = 0usize;
    let mut position = bytes.len();
    while position > 0 {
        position -= 1;
        match bytes[position] {
            b')' | b']' => depth += 1,
            b'(' | b'[' | b'{' => depth = depth.checked_sub(1)?,
            b'}' if depth > 0 => depth += 1,
            b'}' => {
                let open = matching_open_brace(segment, position)?;
                if let Some(found) = early_return_guard(segment, open, position) {
                    return Some(found);
                }
                position = open;
            }
            _ => {}
        }
    }
    None
}

/// The condition and `if` offset when `segment[open..=close]` is the block
/// of a statement-starting `if` that holds no nested block and ends in a
/// `return` statement.
fn early_return_guard(segment: &str, open: usize, close: usize) -> Option<(String, usize)> {
    let block = segment.get(open + 1..close)?;
    if block.contains(['{', '}']) {
        return None;
    }
    let last = block
        .split(';')
        .map(str::trim)
        .rfind(|statement| !statement.is_empty())?;
    if whole_word_offsets(last, "return").first() != Some(&0) {
        return None;
    }
    let head = segment.get(..open)?;
    let (condition, keyword) = if_condition_opening(head)?;
    let before = head.get(..keyword)?.trim_end();
    if !(before.is_empty() || before.ends_with([';', '{', '}'])) {
        return None;
    }
    Some((condition, keyword))
}

/// The offset of the `{` that the `}` at `close` closes, counting only
/// braces (comments and strings are already masked).
fn matching_open_brace(text: &str, close: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, byte) in text.as_bytes().get(..close)?.iter().enumerate().rev() {
        match byte {
            b'}' => depth += 1,
            b'{' if depth == 0 => return Some(index),
            b'{' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// The values a primitive integer type holds, or `None` for any other type
/// name (an alias such as `type Small = u32` is not read).
fn integer_range(type_name: &str) -> Option<(i128, i128)> {
    Some(match type_name {
        "u8" => (0, u8::MAX.into()),
        "u16" => (0, u16::MAX.into()),
        "u32" => (0, u32::MAX.into()),
        "u64" => (0, u64::MAX.into()),
        // `integer_value` reads at most `i128::MAX`.
        "u128" => (0, i128::MAX),
        "usize" => (0, u32::MAX.into()),
        "i8" => (i8::MIN.into(), i8::MAX.into()),
        "i16" => (i16::MIN.into(), i16::MAX.into()),
        "i32" => (i32::MIN.into(), i32::MAX.into()),
        "i64" => (i64::MIN.into(), i64::MAX.into()),
        "i128" => (i128::MIN, i128::MAX),
        "isize" => (i32::MIN.into(), i32::MAX.into()),
        _ => return None,
    })
}

/// Whether `value` is representable in `range` without wrapping. `usize`
/// and `isize` use the 32-bit range, which every supported target holds.
fn fits(value: i128, (min, max): (i128, i128)) -> bool {
    (min..=max).contains(&value)
}

/// The offset of the innermost `{` still open at the end of `before`, or
/// `None` when the innermost open delimiter is a `(` or `[`.
fn innermost_open_brace(before: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (index, byte) in before.bytes().enumerate().rev() {
        match byte {
            b'}' | b')' | b']' => depth += 1,
            b'{' | b'(' | b'[' => {
                if depth == 0 {
                    return (byte == b'{').then_some(index);
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    None
}

/// The other side of a guard's comparison: an integer literal, or an
/// upper-case name (`LIMIT`) the caller may resolve to a `const`.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Bound {
    Literal(i128),
    /// A float literal, as written; read only against a float parameter.
    Float(String),
    Named(String),
}

/// Whether `text` is named like a constant: upper-case letters, digits and
/// underscores, starting with a letter. A lower-case side is read as the
/// parameter, so `x > y` keeps refusing.
fn is_constant_name(text: &str) -> bool {
    is_identifier(text)
        && text.starts_with(|ch: char| ch.is_ascii_uppercase())
        && text
            .chars()
            .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
}

/// `x > 10`, `10 < x` or `x > LIMIT` (optionally parenthesized) as the
/// parameter, the comparison with the parameter on the left, and the bound.
fn parameter_comparison(condition: &str) -> Option<(String, Comparison, Bound)> {
    let mut condition = condition.trim();
    while let Some(inner) = condition
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
    {
        condition = inner.trim();
    }
    if condition.contains(['(', ')', '&', '|', '!']) && !condition.contains("!=") {
        return None;
    }
    let (at, width, comparison) = single_comparison(condition)?;
    let left = condition.get(..at)?.trim();
    let right = condition.get(at + width..)?.trim();
    // A literal bound takes any identifier as the parameter, upper-case
    // included (`X > 10`); only between two names does the upper-case one
    // read as the bound.
    let named = |bound: &str, parameter: &str| {
        is_constant_name(bound) && is_identifier(parameter) && !is_constant_name(parameter)
    };
    match (integer_value(left), integer_value(right)) {
        (None, Some(bound)) if is_identifier(left) => {
            Some((left.to_string(), comparison, Bound::Literal(bound)))
        }
        (Some(bound), None) if is_identifier(right) => Some((
            right.to_string(),
            comparison.flipped(),
            Bound::Literal(bound),
        )),
        (None, None) if is_identifier(left) && is_float_literal(right) => Some((
            left.to_string(),
            comparison,
            Bound::Float(right.to_string()),
        )),
        (None, None) if is_identifier(right) && is_float_literal(left) => Some((
            right.to_string(),
            comparison.flipped(),
            Bound::Float(left.to_string()),
        )),
        (None, None) if named(right, left) => Some((
            left.to_string(),
            comparison,
            Bound::Named(right.to_string()),
        )),
        (None, None) if named(left, right) => Some((
            right.to_string(),
            comparison.flipped(),
            Bound::Named(left.to_string()),
        )),
        _ => None,
    }
}

/// The integer value of the bound `name` in a guard of `owner` (#7964):
/// exactly one `const`/`static` of that name in the indexed files, a
/// file-level `const name: <integer type> = <integer literal>;` in the
/// owner's own file, with no import binding the name there, the owner
/// outside any inline `mod`, and no macro in that file that may declare
/// items the owner sees. Anything else is unread.
pub(in crate::analysis) fn named_integer_bound(
    index: &crate::analysis::rust_index::RustIndex,
    owner: &FunctionSummary,
    name: &str,
) -> Option<i128> {
    use ra_ap_syntax::{AstNode, ast, ast::HasAttrs, ast::HasName};
    let mut declarations = 0usize;
    let mut owner_source = None;
    for (path, file) in index.files().iter() {
        let masked = mask_comments_and_strings(&file.source);
        declarations += whole_word_offsets(&masked, name)
            .into_iter()
            .filter(|offset| {
                let before = masked[..*offset].trim_end();
                let before = before.strip_suffix("mut").map_or(before, str::trim_end);
                before.ends_with("const") || before.ends_with("static")
            })
            .count();
        if *path == owner.file {
            owner_source = Some(file.source.to_string());
        }
    }
    let source = owner_source?;
    let source = source.as_str();
    if declarations != 1
        || super::may_declare_items_in_owner_scope(source, &owner.name)
        || super::flattened_use_paths(source).iter().any(|import| {
            import.alias.as_deref() == Some(name)
                || (import.alias.is_none() && import.path.rsplit("::").next() == Some(name))
        })
    {
        return None;
    }
    let parse = crate::analysis::syntax::parse_clean_source_file(source)?;
    let mut value = None;
    for node in parse.tree().syntax().descendants() {
        if let Some(function) = ast::Fn::cast(node.clone())
            && function
                .name()
                .is_some_and(|fn_name| fn_name.text() == owner.name)
            && function
                .syntax()
                .ancestors()
                .any(|ancestor| ast::Module::can_cast(ancestor.kind()))
        {
            return None;
        }
        let Some(constant) = ast::Const::cast(node) else {
            continue;
        };
        if constant
            .name()
            .is_none_or(|const_name| const_name.text() != name)
        {
            continue;
        }
        // A `#[cfg(..)]` may remove the `const` under test, leaving a
        // glob-imported item of the same name in its place, so any
        // attribute on it leaves the value unread.
        if !constant
            .syntax()
            .parent()
            .is_some_and(|parent| ast::SourceFile::can_cast(parent.kind()))
            || constant.attrs().next().is_some()
        {
            return None;
        }
        let ty = constant.ty()?.syntax().text().to_string();
        if !matches!(
            ty.trim(),
            "u8" | "u16"
                | "u32"
                | "u64"
                | "u128"
                | "usize"
                | "i8"
                | "i16"
                | "i32"
                | "i64"
                | "i128"
                | "isize"
        ) {
            return None;
        }
        value = Some(integer_value(
            constant.body()?.syntax().text().to_string().trim(),
        )?);
    }
    value
}

/// The one comparison operator in `condition`: its offset, width and kind.
/// `None` when there is none, more than one, or another operator such as
/// `&&`, `||`, `!` or a shift.
fn single_comparison(condition: &str) -> Option<(usize, usize, Comparison)> {
    let bytes = condition.as_bytes();
    let mut found = None;
    let mut index = 0usize;
    while index < bytes.len() {
        let pair = bytes.get(index..index + 2);
        let (width, comparison) = match (bytes[index], pair) {
            (_, Some(b"<=")) => (2, Comparison::LessEqual),
            (_, Some(b">=")) => (2, Comparison::GreaterEqual),
            (_, Some(b"==")) => (2, Comparison::Equal),
            (_, Some(b"!=")) => (2, Comparison::NotEqual),
            (_, Some(b"<<" | b">>")) => return None,
            (b'<', _) => (1, Comparison::Less),
            (b'>', _) => (1, Comparison::Greater),
            (b'=' | b'!', _) => return None,
            _ => {
                index += 1;
                continue;
            }
        };
        if found.is_some() {
            return None;
        }
        found = Some((index, width, comparison));
        index += width;
    }
    found
}

/// Whether the owner text before the guard may give the parameter another
/// value by the time the guard reads it: any loop (its body may run the
/// guard again after a reassignment), or any mention of the parameter other
/// than a plain read in an expression. Telling a call argument (`f(x)`)
/// from a pattern position (`Some(x) =`) needs a parser, so both refuse.
fn may_rebind_before(prelude: &str, parameter: &str) -> bool {
    if ["loop", "while", "for"]
        .iter()
        .any(|keyword| !whole_word_offsets(prelude, keyword).is_empty())
    {
        return true;
    }
    whole_word_offsets(prelude, parameter)
        .into_iter()
        .any(|offset| {
            let prefix = prelude[..offset].trim_end();
            let suffix = prelude[offset + parameter.len()..].trim_start();
            ["let", "mut", "ref", "|", "(", ",", "{", "@", "[", "&"]
                .iter()
                .any(|marker| prefix.ends_with(marker))
                || (prefix.ends_with(':') && !prefix.ends_with("::"))
                || (suffix.starts_with('=') && !suffix.starts_with("=="))
                || [
                    "+=", "-=", "*=", "/=", "%=", "|=", "&=", "^=", "<<=", ">>=", "@", ":",
                ]
                .iter()
                .any(|marker| suffix.starts_with(marker))
        })
}

#[cfg(test)]
mod tests;
