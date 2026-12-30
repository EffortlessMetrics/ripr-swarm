//! RIPR-SPEC-0197 rule 3 short-circuit tails (#7969 grid cell): a bool
//! owner whose whole body is one `&&` chain or one `||` chain of
//! comparisons over its parameters.
//!
//! Rule 3 refuses `&&`/`||` because a pin may never evaluate the changed
//! part. `x == 0 && y == 1` pinned only at `(1, 5)` returns `false` from
//! `x == 0` alone; the changed `y == 1` never runs. This gate admits the
//! chain only when ripr can show that some pinned call evaluates every
//! operand: the test passes literal arguments (directly, through a
//! constant-row table, or through a check helper's calls), and on one of
//! those runs every operand but the last takes the value that does not
//! short-circuit (`true` for `&&`, `false` for `||`).
//!
//! Each operand is a bool parameter after any number of `!`, or one
//! comparison of two atoms with no leading `!` (`!x == 0` is `(!x) == 0`).
//! An atom is a parameter, a plain integer or bool literal, an unescaped
//! char literal, or a parameter `%` or `/` a nonzero integer literal. These operands cannot call, panic or
//! write, so skipping one changes nothing but the value. A chain mixing
//! `&&` and `||`, a call, an index, a field, a cast, a parenthesis or any
//! other text is not read (fail closed).

use super::closure_adaptor::{call_count, literal_boundary, top_level_arguments};
use super::whole_word_offsets;
use crate::analysis::extract::{mask_comments_and_strings, rust_identity_spans};
use crate::analysis::rust_index::TestSummary;
use crate::analysis::syntax::{HelperLoan, constant_table_column_around};

/// The admitted chain: its operator, the owner's parameters in order, and
/// its operands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis::classify) struct ShortCircuitTail {
    /// `&&` or `||`.
    operator: &'static str,
    parameters: Vec<String>,
    operands: Vec<Operand>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Operand {
    negations: usize,
    kind: OperandKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum OperandKind {
    /// A bool parameter.
    Flag(usize),
    Compare {
        left: Atom,
        operator: &'static str,
        right: Atom,
    },
    /// A parenthesized `&&`/`||` subchain of bool parameters only (#22257).
    Nested(Box<ShortCircuitTail>),
    /// `{parameter}.is_empty()` on a plain parameter name (#22257).
    IsEmpty(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Atom {
    Parameter(usize),
    Literal(String),
    /// A parameter `%` or `/` a nonzero integer literal.
    Arithmetic {
        parameter: usize,
        operator: char,
        divisor: i128,
    },
}

/// One comparison operand changed between the two chains while the rest of
/// each chain is unchanged.
pub(in crate::analysis::classify) struct GuardedReturnChange<'a> {
    pub(in crate::analysis::classify) gate_name: String,
    changed_operand: usize,
    before_tail: &'a ShortCircuitTail,
    after_tail: &'a ShortCircuitTail,
}

impl GuardedReturnChange<'_> {
    pub(in crate::analysis::classify) fn paired_through_gate(
        &self,
        test: &TestSummary,
        arguments: &[String],
        line: usize,
        owner: &str,
    ) -> bool {
        self.witnessed_by(test, arguments, line, owner)
            || self.behavior_preserving_limit_row(test, arguments, line, owner)
    }

    pub(in crate::analysis::classify) fn witnessed_by(
        &self,
        test: &TestSummary,
        arguments: &[String],
        line: usize,
        owner: &str,
    ) -> bool {
        let Some(runs) = argument_runs(test, None, arguments, line, owner) else {
            return false;
        };
        runs.iter().any(|row| {
            matches!(
                (
                    self.before_tail.evaluate_run(row),
                    self.after_tail.evaluate_run(row)
                ),
                (Some(old), Some(new)) if old != new
            )
        })
    }

    /// A behavior-preserving comparison rewrite (`level >= 3` to `3 <= level`)
    /// still credits when some observed call passes the limit through an open
    /// bool gate (#7969 table rows); calls that never pass the limit stay on
    /// main's `propagation_unknown` reading.
    fn behavior_preserving_limit_row(
        &self,
        test: &TestSummary,
        arguments: &[String],
        line: usize,
        owner: &str,
    ) -> bool {
        let Some(before) = self.before_tail.operands.get(self.changed_operand) else {
            return false;
        };
        let Some(after) = self.after_tail.operands.get(self.changed_operand) else {
            return false;
        };
        if !integer_compare_membership_equivalent(
            before,
            after,
            self.before_tail.parameters.len(),
        ) {
            return false;
        }
        let Some((parameter, limit)) = integer_compare_threshold(before) else {
            return false;
        };
        let Some(runs) = argument_runs(test, None, arguments, line, owner) else {
            return false;
        };
        runs.iter().any(|row| {
            self.after_tail
                .operands_reach(self.changed_operand, row)
                && row.get(parameter).is_some_and(|value| {
                    value
                        .as_deref()
                        .and_then(|text| Value::read(text))
                        .is_some_and(|parsed| matches!(parsed, Value::Integer(integer) if integer == limit))
                })
        })
    }
}

const COMPARISONS: &[&str] = &["==", "!=", "<=", ">=", "<", ">"];

impl ShortCircuitTail {
    /// The chain when `changed` (the owner's whole tail) is one, and
    /// `function` (the owner's text from `fn`) declares plain identifier
    /// parameters with no receiver.
    pub(in crate::analysis::classify) fn parse(function: &str, changed: &str) -> Option<Self> {
        Self::parse_chain_by(function, changed, |parameters| {
            Self::from_chain(parameters, changed)
        })
    }

    fn parse_chain_by(
        function: &str,
        changed: &str,
        read: impl FnOnce(Vec<String>) -> Option<Self>,
    ) -> Option<Self> {
        let parameters = parameter_names(function)?;
        // The chain must be the whole body: an earlier statement could
        // rebind a parameter (`let x = x + 1;`), and then the call's
        // arguments are not the values the chain reads.
        if !is_whole_body(function, changed) {
            return None;
        }
        let chain = read(parameters)?;
        // #15030: a string literal compares by its text only against a plain
        // string parameter; another type may carry its own
        // `PartialEq<&str>`, so its `==` is not text equality.
        let types = parameter_types(function)?;
        chain
            .operands
            .iter()
            .all(|operand| operand.string_compare_is_plain(&types))
            .then_some(chain)
    }

    /// A comparison edit with every other operand unchanged between the two
    /// chains (#19523, #22257).
    pub(in crate::analysis::classify) fn comparison_gate<'a>(
        &'a self,
        before: &'a Self,
    ) -> Option<GuardedReturnChange<'a>> {
        if self.operator != before.operator || self.parameters != before.parameters {
            return None;
        }
        if self.operands.len() != before.operands.len() || self.operands.len() < 2 {
            return None;
        }
        let mut changed = None;
        for index in 0..self.operands.len() {
            if self.operands[index] != before.operands[index] {
                if changed.is_some() {
                    return None;
                }
                changed = Some(index);
            }
        }
        let changed = changed?;
        if !matches!(self.operands[changed].kind, OperandKind::Compare { .. })
            || !matches!(before.operands[changed].kind, OperandKind::Compare { .. })
        {
            return None;
        }
        let gate_name = (0..self.operands.len())
            .find(|&index| index != changed && self.operands[index] == before.operands[index])
            .and_then(|index| self.operand_label(index))
            .unwrap_or_else(|| "operands".to_string());
        Some(GuardedReturnChange {
            gate_name,
            changed_operand: changed,
            before_tail: before,
            after_tail: self,
        })
    }

    /// The chain when `unpaired_return_gate` refuses false `exposed` credit
    /// (#22257): `return`, outer parentheses, `&`/`|`, nested bool groups,
    /// parenthesized comparison operands, and `s.is_empty()` on a parameter.
    pub(in crate::analysis::classify) fn parse_unpaired_return(
        function: &str,
        changed: &str,
        grouped: bool,
    ) -> Option<Self> {
        let parameters = parameter_names(function)?;
        let text = unpaired_tail_text(changed);
        let body_tail = owner_body_tail(function).map(|body| unpaired_tail_text(&body));
        if !is_whole_body_for_unpaired(function, changed) && body_tail.as_ref() != Some(&text) {
            return None;
        }
        let chain = Self::from_operands_unpaired(parameters, &text, grouped)?;
        let types = parameter_types(function)?;
        chain
            .operands
            .iter()
            .all(|operand| operand.string_compare_is_plain(&types))
            .then_some(chain)
    }

    /// [`Self::with_chain`] for [`Self::parse_unpaired_return`].
    pub(in crate::analysis::classify) fn with_unpaired_chain(&self, chain: &str) -> Option<Self> {
        let text = unpaired_tail_text(chain);
        Self::from_operands_unpaired(self.parameters.clone(), &text, true)
    }

    /// Evaluate this chain on one owner-call argument row.
    fn operands_reach(&self, operand: usize, values: &[Option<String>]) -> bool {
        if operand >= self.operands.len() {
            return false;
        }
        match self.operator {
            "&&" => (0..operand).all(|index| self.operands[index].evaluate(values) == Some(true)),
            "||" => (0..operand).all(|index| self.operands[index].evaluate(values) == Some(false)),
            _ => false,
        }
    }

    pub(in crate::analysis::classify) fn evaluate_run(
        &self,
        values: &[Option<String>],
    ) -> Option<bool> {
        match self.operator {
            "&&" => {
                let mut operands = self.operands.iter();
                let mut folded = operands.next()?.evaluate(values)?;
                for operand in operands {
                    if !folded {
                        return Some(false);
                    }
                    folded = operand.evaluate(values)?;
                }
                Some(folded)
            }
            "||" => {
                let mut operands = self.operands.iter();
                let mut folded = operands.next()?.evaluate(values)?;
                for operand in operands {
                    if folded {
                        return Some(true);
                    }
                    folded = operand.evaluate(values)?;
                }
                Some(folded)
            }
            "&" => {
                let mut folded = true;
                for operand in &self.operands {
                    folded &= operand.evaluate(values)?;
                }
                Some(folded)
            }
            "|" => {
                let mut folded = false;
                for operand in &self.operands {
                    folded |= operand.evaluate(values)?;
                }
                Some(folded)
            }
            _ => None,
        }
    }

    fn operand_label(&self, index: usize) -> Option<String> {
        match &self.operands.get(index)?.kind {
            OperandKind::Flag(parameter) => self.parameters.get(*parameter).cloned(),
            OperandKind::Compare {
                left,
                operator,
                right,
            } => Some(format!(
                "{} {operator} {}",
                self.atom_text(left),
                self.atom_text(right)
            )),
            OperandKind::Nested(_) => Some("group".to_string()),
            OperandKind::IsEmpty(parameter) => self
                .parameters
                .get(*parameter)
                .map(|name| format!("{name}.is_empty()")),
        }
    }

    fn atom_text(&self, atom: &Atom) -> String {
        match atom {
            Atom::Parameter(parameter) => {
                self.parameters.get(*parameter).cloned().unwrap_or_default()
            }
            Atom::Literal(literal) => literal.clone(),
            Atom::Arithmetic {
                parameter,
                operator,
                divisor,
            } => format!(
                "{} {operator} {divisor}",
                self.parameters.get(*parameter).cloned().unwrap_or_default()
            ),
        }
    }

    /// The owner's parameters in declaration order.
    pub(in crate::analysis::classify) fn parameters(&self) -> &[String] {
        &self.parameters
    }

    /// `chain` over the same parameters: the pre-edit chain of an edit that
    /// `self` is the post-edit chain of.
    pub(in crate::analysis::classify) fn with_chain(&self, chain: &str) -> Option<Self> {
        Self::from_chain(self.parameters.clone(), chain)
    }

    /// The chain `changed` over the named `parameters`, with no claim about
    /// where the chain sits in an owner's body.
    pub(in crate::analysis::classify) fn from_chain(
        parameters: Vec<String>,
        changed: &str,
    ) -> Option<Self> {
        Self::from_operands(parameters, changed, parse_operand)
    }

    fn from_operands(
        parameters: Vec<String>,
        changed: &str,
        read: fn(&str, &[String]) -> Option<Operand>,
    ) -> Option<Self> {
        // Split where the masked text holds the operator, so a `&&` inside
        // a string or comment is never one; read operands from the original
        // text, which masking keeps aligned byte for byte.
        let masked = mask_comments_and_strings(changed);
        if masked.len() != changed.len() || masked.contains("//") || masked.contains("/*") {
            return None;
        }
        let operator = match (masked.contains("&&"), masked.contains("||")) {
            (true, false) => "&&",
            (false, true) => "||",
            _ => return None,
        };
        let mut operands = Vec::new();
        let mut start = 0;
        for (at, _) in masked.match_indices(operator) {
            operands.push(read(&changed[start..at], &parameters)?);
            start = at + operator.len();
        }
        operands.push(read(&changed[start..], &parameters)?);
        (operands.len() >= 2).then_some(Self {
            operator,
            parameters,
            operands,
        })
    }

    fn from_operands_unpaired(
        parameters: Vec<String>,
        changed: &str,
        grouped: bool,
    ) -> Option<Self> {
        let plain = super::super::arm_selection::without_comments(changed)
            .unwrap_or_else(|| changed.to_string());
        let masked = mask_comments_and_strings(&plain);
        if masked.len() != plain.len() || masked.contains("//") || masked.contains("/*") {
            return None;
        }
        let operator = detect_unpaired_operator(&masked)?;
        let _ = grouped;
        let slices = split_unpaired_operands(&plain, &masked, operator)?;
        let operands = slices
            .iter()
            .map(|slice| parse_unpaired_operand(slice, &parameters))
            .collect::<Option<Vec<_>>>()?;
        (operands.len() >= 2).then_some(Self {
            operator,
            parameters,
            operands,
        })
    }

    /// #7970: whether `self` (the edited chain) differs from `before` in
    /// some operands and, on every run in `runs`, none of those operands is
    /// evaluated. `||` returns at the first `true` operand and `&&` at the
    /// first `false` one, so an operand is evaluated only when every earlier
    /// operand took the value that does not short-circuit.
    ///
    /// Fail closed toward `false` (the question stays open): `true` needs the
    /// same operator, parameters and operand count, at least one changed
    /// operand, at least one run, and on every run all arguments readable and
    /// some operand before the earliest changed one short-circuiting.
    pub(in crate::analysis::classify) fn changed_operands_never_evaluated(
        &self,
        before: &Self,
        runs: &[Vec<Option<String>>],
    ) -> bool {
        if self.operator != before.operator
            || self.parameters != before.parameters
            || self.operands.len() != before.operands.len()
            || runs.is_empty()
        {
            return false;
        }
        // The earliest changed operand is evaluated whenever any changed
        // one is, so the operands before it decide every run.
        let Some(first) =
            (0..self.operands.len()).find(|&at| self.operands[at] != before.operands[at])
        else {
            return false;
        };
        let continues = self.operator == "&&";
        runs.iter().all(|values| {
            if !values.iter().all(Option::is_some) {
                return false;
            }
            for operand in &self.operands[..first] {
                match operand.evaluate(values) {
                    Some(value) if value == continues => {}
                    Some(_) => return true,
                    None => return false,
                }
            }
            false
        })
    }

    /// #6488: whether `runs` (one per owner call, literal arguments) form a
    /// truth table that tells this all-bool chain from every one-step
    /// mutation of it: the other connective, the constant `true`, the
    /// constant `false`, and the chain with any one operand negated. Each
    /// needs a run on which its value differs from the chain's.
    ///
    /// Fail closed toward `false`: a comparison operand (its boundary is a
    /// literal question, not a truth-table one), no run, a run with an
    /// unreadable argument, or any mutation the runs cannot separate.
    pub(in crate::analysis::classify) fn runs_tell_apart_one_step_mutants(
        &self,
        runs: &[Vec<Option<String>>],
    ) -> bool {
        if runs.is_empty()
            || !self
                .operands
                .iter()
                .all(|operand| matches!(operand.kind, OperandKind::Flag(_)))
            || !runs.iter().all(|values| values.iter().all(Option::is_some))
        {
            return false;
        }
        let evaluate = |negated: Option<usize>, connective: &str, values: &[Option<String>]| {
            let mut operands = self.operands.iter().enumerate().map(|(at, operand)| {
                operand
                    .evaluate(values)
                    .map(|value| if negated == Some(at) { !value } else { value })
            });
            let mut folded = operands.next().flatten()?;
            for operand in operands {
                let operand = operand?;
                folded = if connective == "&&" {
                    folded && operand
                } else {
                    folded || operand
                };
            }
            Some(folded)
        };
        let other = if self.operator == "&&" { "||" } else { "&&" };
        let separates = |mutant: &dyn Fn(&[Option<String>]) -> Option<bool>| {
            runs.iter().any(|values| {
                match (evaluate(None, self.operator, values), mutant(values)) {
                    (Some(chain), Some(mutated)) => chain != mutated,
                    _ => false,
                }
            })
        };
        separates(&|values| evaluate(None, other, values))
            && separates(&|_| Some(true))
            && separates(&|_| Some(false))
            && (0..self.operands.len())
                .all(|at| separates(&|values| evaluate(Some(at), self.operator, values)))
    }

    /// Whether some run of the pinned call `call_text` (of `name`)
    /// evaluates every operand. Every argument the chain reads must be
    /// readable on that run; an unreadable run never counts.
    pub(in crate::analysis::classify) fn pinned_call_evaluates_every_operand(
        &self,
        test: &TestSummary,
        loan: Option<&HelperLoan>,
        call_text: &str,
        call_line: usize,
        name: &str,
    ) -> bool {
        let Some(arguments) = call_arguments(call_text, name) else {
            return false;
        };
        if arguments.len() != self.parameters.len() {
            return false;
        }
        let Some(runs) = argument_runs(test, loan, &arguments, call_line, name) else {
            return false;
        };
        let continues = self.operator == "&&";
        // A run counts only when every argument reads, the last operand's
        // included: the spec's run check reads the whole call.
        runs.iter().any(|values| {
            values.iter().all(Option::is_some)
                && self.operands[..self.operands.len() - 1]
                    .iter()
                    .all(|operand| operand.evaluate(values) == Some(continues))
        })
    }
}

/// #8361: an edit whose only difference is whole operands of one top-level
/// `&&` chain or one `||` chain (a dropped or an added guard), in a bool
/// owner whose whole body is that tail.
///
/// `g && x` and `x` return the same value on every input where `g` is
/// `true`, and `g || x` and `x` wherever `g` is `false`. A pinned call
/// whose literal arguments give every such operand that value runs both
/// versions to the same result, so no assertion on that call can notice the
/// edit. The operands that differ are read as [`ShortCircuitTail`] operands
/// (a bool parameter or one comparison over parameters and literals: they
/// cannot call, panic or write); the operands both versions keep are
/// compared as text and never read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis::classify) struct GuardOperandChange {
    /// `&&` or `||`.
    operator: &'static str,
    parameters: Vec<String>,
    /// The operands only one version holds.
    differing: Vec<Operand>,
}

impl GuardOperandChange {
    /// The change when `changed` (the owner's whole tail) and `before` (its
    /// pre-edit text) are the same chain but for whole top-level operands
    /// that only one of them holds. `None` for anything else: a rewritten
    /// operand, both operators, a differing operand inside a parenthesis or
    /// one this module cannot evaluate.
    pub(in crate::analysis::classify) fn read(
        function: &str,
        changed: &str,
        before: &str,
    ) -> Option<Self> {
        let parameters = parameter_names(function)?;
        // As for `ShortCircuitTail::parse`: an earlier statement could
        // rebind a parameter, so the call's arguments must be what the
        // operands read.
        if !is_whole_body(function, changed) {
            return None;
        }
        let before = before.trim().trim_end_matches(';').trim();
        let before = before.strip_prefix("return ").map_or(before, str::trim);
        // #14194 review: the direction is chosen by operand structure, not by
        // byte length. Layout whitespace in the retained operand can make the
        // shorter chain the longer string, which inverted the direction and
        // silently skipped the rule (fail-open). Trying both orders and keeping
        // the one that reads removes the byte-length guess entirely.
        let attempt = |longer: &str, shorter: &str| -> Option<(&'static str, Vec<Operand>)> {
            let masked = mask_comments_and_strings(longer);
            if masked.len() != longer.len() || masked.contains("//") || masked.contains("/*") {
                return None;
            }
            let operator = match (masked.contains("&&"), masked.contains("||")) {
                (true, false) => "&&",
                (false, true) => "||",
                _ => return None,
            };
            let longer_operands = top_level_operands(longer, operator)?;
            let shorter_operands = top_level_operands(shorter, operator)?;
            if shorter_operands.len() >= longer_operands.len() {
                return None;
            }
            // The shorter version's operands must be the longer one's, in
            // order, with nothing rewritten; what is left over differs.
            // They are compared as Rust token sequences (#15149): whitespace
            // between tokens is layout, but it still separates words
            // (`a as u8` is not `aasu8`), and inside a string literal it is
            // content, so `check(n, "a  b")` and `check(n, "a b")` are
            // different operands (#14194 review).
            let mut kept = shorter_operands
                .iter()
                .map(|text| operand_tokens(text))
                .peekable();
            let mut differing = Vec::new();
            for operand in &longer_operands {
                if kept
                    .peek()
                    .is_some_and(|next| *next == operand_tokens(operand))
                {
                    kept.next();
                } else {
                    differing.push(parse_operand(operand, &parameters)?);
                }
            }
            (kept.next().is_none() && !differing.is_empty()).then_some((operator, differing))
        };
        let (operator, differing) =
            attempt(before, changed).or_else(|| attempt(changed, before))?;
        Some(Self {
            operator,
            parameters,
            differing,
        })
    }

    /// Whether both versions provably return the same value on every run
    /// of the pinned call `call_text` (of `name`): every argument reads and
    /// every differing operand takes the value that leaves its chain
    /// unchanged. An unreadable run, or no run, answers `false` (the pin
    /// keeps its current reading).
    pub(in crate::analysis::classify) fn pinned_call_agrees(
        &self,
        test: &TestSummary,
        loan: Option<&HelperLoan>,
        call_text: &str,
        call_line: usize,
        name: &str,
    ) -> bool {
        let Some(arguments) = call_arguments(call_text, name) else {
            return false;
        };
        if arguments.len() != self.parameters.len() {
            return false;
        }
        let Some(runs) = argument_runs(test, loan, &arguments, call_line, name) else {
            return false;
        };
        self.runs_agree(&runs)
    }

    fn runs_agree(&self, runs: &[Vec<Option<String>>]) -> bool {
        let identity = self.operator == "&&";
        !runs.is_empty()
            && runs.iter().all(|values| {
                values.iter().all(Option::is_some)
                    && self
                        .differing
                        .iter()
                        .all(|operand| operand.evaluate(values) == Some(identity))
            })
    }
}

/// `text` as the sequence of words, literals and punctuation runs it holds.
/// Layout whitespace separates words but is not part of an operand's
/// identity, so `n % 2 == 0` and `n%2==0` are the same sequence. Word
/// boundaries stay significant: `a as u8` is three words and `aasu8` one, so
/// an edit that merges an identifier, keyword, type or number across a space
/// is a rewritten operand, not a retained one (#15149). Adjacent punctuation
/// is one run whatever the spacing inside it (`Vec<Vec<u8> >` and
/// `Vec<Vec<u8>>`, `> =` and `>=`), because splitting it into Rust tokens
/// would read some layout-only edits as rewrites and so drop the
/// withholding (#15537 review). Every literal is one entry copied verbatim,
/// since whitespace inside it is content. The literal ranges come from the
/// shared lexical scanner, so a quote inside a char literal (`'"'`) or a raw
/// string cannot flip the string tracking (#14194 review).
fn operand_tokens(text: &str) -> Vec<String> {
    let spans = rust_identity_spans(text);
    let mut tokens = Vec::new();
    let mut punctuation = String::new();
    let mut at = 0;
    for (start, end) in spans.literal_ranges {
        if start < at || end >= text.len() {
            continue;
        }
        push_code_tokens(&text[at..start], &mut punctuation, &mut tokens);
        flush_punctuation(&mut punctuation, &mut tokens);
        tokens.push(text[start..=end].to_string());
        at = end + 1;
    }
    push_code_tokens(&text[at..], &mut punctuation, &mut tokens);
    flush_punctuation(&mut punctuation, &mut tokens);
    tokens
}

fn flush_punctuation(punctuation: &mut String, tokens: &mut Vec<String>) {
    if !punctuation.is_empty() {
        tokens.push(std::mem::take(punctuation));
    }
}

/// The words of `code`, a stretch of operand text that holds no literal,
/// with the punctuation between them gathered into `punctuation` runs. A
/// word is a run of identifier characters, digits included; a `.` is always
/// punctuation, so `1.5` is `1`, `.`, `5`. Absorbing a decimal point into a
/// number read the `0.0` of `x.0.0` as one word but `x.0 .0` as two, so a
/// tuple-field spacing edit looked like a rewrite and dropped the withholding
/// (#15537 review). Whitespace inside a punctuation run is dropped, so the
/// run continues across it.
fn push_code_tokens(code: &str, punctuation: &mut String, tokens: &mut Vec<String>) {
    let is_word = |ch: char| ch == '_' || ch.is_alphanumeric();
    let mut rest = code;
    while let Some(first) = rest.chars().next() {
        if first.is_whitespace() {
            rest = &rest[first.len_utf8()..];
            continue;
        }
        if !is_word(first) {
            punctuation.push(first);
            rest = &rest[first.len_utf8()..];
            continue;
        }
        let end = rest.find(|ch: char| !is_word(ch)).unwrap_or(rest.len());
        flush_punctuation(punctuation, tokens);
        tokens.push(rest[..end].to_string());
        rest = &rest[end..];
    }
}

/// `text` split at each `operator` outside every parenthesis, bracket and
/// brace. `None` when `operator` also appears inside one (the chain is then
/// not one flat list of operands) or the delimiters do not balance.
fn top_level_operands<'a>(text: &'a str, operator: &str) -> Option<Vec<&'a str>> {
    let masked = mask_comments_and_strings(text);
    if masked.len() != text.len() {
        return None;
    }
    let bytes = masked.as_bytes();
    let mut operands = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.checked_sub(1)?,
            _ if bytes[at..].starts_with(operator.as_bytes()) => {
                if depth != 0 {
                    return None;
                }
                operands.push(&text[start..at]);
                at += operator.len();
                start = at;
                continue;
            }
            _ => {}
        }
        at += 1;
    }
    if depth != 0 {
        return None;
    }
    operands.push(&text[start..]);
    Some(operands)
}

impl Operand {
    /// Whether a comparison with a string literal compares a parameter
    /// declared as a plain string type (`&str`, `String`, `&String`) by
    /// `==` or `!=`.
    fn string_compare_is_plain(&self, types: &[String]) -> bool {
        if matches!(
            &self.kind,
            OperandKind::Flag(_) | OperandKind::Nested(_) | OperandKind::IsEmpty(_)
        ) {
            return true;
        }
        let OperandKind::Compare {
            left,
            operator,
            right,
        } = &self.kind
        else {
            return true;
        };
        let is_string = |atom: &Atom| match atom {
            Atom::Literal(literal) => matches!(Value::read(literal), Some(Value::Str(_))),
            _ => false,
        };
        if !is_string(left) && !is_string(right) {
            return true;
        }
        // Only text equality is read; string ordering is not.
        matches!(*operator, "==" | "!=")
            && [left, right].into_iter().all(|atom| match atom {
                Atom::Parameter(parameter) => types
                    .get(*parameter)
                    .is_some_and(|ty| super::super::infection::is_plain_string_type(ty)),
                Atom::Literal(_) => true,
                Atom::Arithmetic { .. } => false,
            })
    }

    fn evaluate(&self, values: &[Option<String>]) -> Option<bool> {
        let value = match &self.kind {
            OperandKind::Flag(parameter) => match values.get(*parameter)?.as_deref()? {
                "true" => true,
                "false" => false,
                _ => return None,
            },
            OperandKind::Compare {
                left,
                operator,
                right,
            } => compare(&left.value(values)?, operator, &right.value(values)?)?,
            OperandKind::Nested(chain) => chain.evaluate_run(values)?,
            OperandKind::IsEmpty(parameter) => {
                let argument = values.get(*parameter)?.as_deref()?;
                plain_string_body(argument).map(str::is_empty)?
            }
        };
        Some(if self.negations.is_multiple_of(2) {
            value
        } else {
            !value
        })
    }
}

impl Atom {
    fn value(&self, values: &[Option<String>]) -> Option<Value> {
        match self {
            Self::Parameter(parameter) => Value::read(values.get(*parameter)?.as_deref()?),
            Self::Literal(literal) => Value::read(literal),
            Self::Arithmetic {
                parameter,
                operator,
                divisor,
            } => {
                let Value::Integer(value) = Value::read(values.get(*parameter)?.as_deref()?)?
                else {
                    return None;
                };
                Some(Value::Integer(match operator {
                    '%' => value.checked_rem(*divisor)?,
                    _ => value.checked_div(*divisor)?,
                }))
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Value {
    Integer(i128),
    Bool(bool),
    Char(String),
    /// #15030: an escape-free string literal's text.
    Str(String),
}

impl Value {
    /// A plain integer, bool or char literal; floats are not read, so no
    /// rounding question arises.
    fn read(text: &str) -> Option<Self> {
        if let Some(body) = plain_string_body(text) {
            return Some(Self::Str(body.to_string()));
        }
        let text = literal_boundary(text)?;
        match text.as_str() {
            "true" => return Some(Self::Bool(true)),
            "false" => return Some(Self::Bool(false)),
            _ => {}
        }
        if let Some(body) = text
            .strip_prefix('\'')
            .and_then(|rest| rest.strip_suffix('\''))
        {
            // Only an unescaped char compares by its text: `'\n'` and a
            // decoded escape could name one char two ways.
            let mut chars = body.chars();
            return match (chars.next(), chars.next()) {
                (Some(character), None) if character != '\\' => {
                    Some(Self::Char(character.to_string()))
                }
                _ => None,
            };
        }
        if text.contains('.') {
            return None;
        }
        text.replace('_', "").parse().ok().map(Self::Integer)
    }
}

fn integer_compare_threshold(operand: &Operand) -> Option<(usize, i128)> {
    let OperandKind::Compare {
        left,
        operator: _,
        right,
    } = &operand.kind
    else {
        return None;
    };
    match (left, right) {
        (Atom::Parameter(parameter), Atom::Literal(literal)) => {
            let Value::Integer(limit) = Value::read(literal)? else {
                return None;
            };
            Some((*parameter, limit))
        }
        (Atom::Literal(literal), Atom::Parameter(parameter)) => {
            let Value::Integer(limit) = Value::read(literal)? else {
                return None;
            };
            Some((*parameter, limit))
        }
        _ => None,
    }
}

fn integer_compare_membership_equivalent(
    before: &Operand,
    after: &Operand,
    parameter_count: usize,
) -> bool {
    let Some((parameter, limit)) = integer_compare_threshold(before) else {
        return false;
    };
    if integer_compare_threshold(after) != Some((parameter, limit)) {
        return false;
    }
  let probes = [limit.saturating_sub(1), limit, limit.saturating_add(1), limit.saturating_add(2)];
  probes.iter().all(|probe| {
    evaluate_compare_operand(before, parameter, parameter_count, *probe)
      == evaluate_compare_operand(after, parameter, parameter_count, *probe)
  })
}

fn evaluate_compare_operand(
    operand: &Operand,
    parameter: usize,
    parameter_count: usize,
    value: i128,
) -> Option<bool> {
    let mut row = vec![Some("true".to_string()); parameter_count];
    row[parameter] = Some(value.to_string());
    operand.evaluate(&row)
}

fn compare(left: &Value, operator: &str, right: &Value) -> Option<bool> {
    let ordering = match (left, right) {
        (Value::Integer(left), Value::Integer(right)) => left.cmp(right),
        (Value::Bool(left), Value::Bool(right)) => left.cmp(right),
        (Value::Char(left), Value::Char(right)) | (Value::Str(left), Value::Str(right))
            if matches!(operator, "==" | "!=") =>
        {
            left.cmp(right)
        }
        _ => return None,
    };
    Some(match operator {
        "==" => ordering.is_eq(),
        "!=" => ordering.is_ne(),
        "<" => ordering.is_lt(),
        "<=" => ordering.is_le(),
        ">" => ordering.is_gt(),
        ">=" => ordering.is_ge(),
        _ => return None,
    })
}

fn normalize_return_expression(changed: &str) -> String {
    let text = changed.trim().trim_end_matches(';').trim();
    text.strip_prefix("return ")
        .map(str::trim)
        .unwrap_or(text)
        .to_string()
}

fn peel_balanced_outer_parens(text: &str) -> &str {
    let mut text = text.trim();
    loop {
        let masked = mask_comments_and_strings(text);
        if masked.len() != text.len() || !masked.starts_with('(') {
            break;
        }
        let Some(close) = super::matching_close(&masked, 0, b'(', b')') else {
            break;
        };
        if masked[close + 1..].trim().is_empty() {
            text = text[1..close].trim();
        } else {
            break;
        }
    }
    text
}

pub(in crate::analysis::classify) fn unpaired_chain_text(changed: &str) -> String {
    unpaired_tail_text(changed)
}

fn unpaired_tail_text(changed: &str) -> String {
    let text = normalize_return_expression(changed);
    peel_balanced_outer_parens(&text).to_string()
}

fn is_whole_body_for_unpaired(function: &str, changed: &str) -> bool {
    let tail = unpaired_tail_text(changed);
    if is_whole_body(function, &tail) || is_whole_body(function, changed) {
        return true;
    }
    owner_body_tail(function).is_some_and(|body| unpaired_tail_text(&body) == tail)
}

fn owner_body_tail(function: &str) -> Option<String> {
    let masked = mask_comments_and_strings(function);
    let close = masked.rfind('}')?;
    let open = super::body_block_open(&masked)?;
    Some(function[open + 1..close].trim().to_string())
}

pub(in crate::analysis::classify) fn unpaired_operator(masked: &str) -> Option<&'static str> {
    detect_unpaired_operator(masked)
}

/// Whether #22257's early refusal (`unpaired_return_gate` with `grouped = false`)
/// may run. Two-operand `&&`/`||` chains already read by #7969 / #21403 — a bare
/// bool parameter beside one comparison (`open && level >= 3`, `(x > 100) &&
/// flag`) — keep their credited table and gap readings; the grouped take-back runs
/// only when a finding would read `exposed`.
pub(in crate::analysis::classify) fn unpaired_return_mask_refusal_applies(
    chain_text: &str,
) -> bool {
    let plain = super::super::arm_selection::without_comments(chain_text)
        .unwrap_or_else(|| chain_text.to_string());
    let masked = mask_comments_and_strings(&plain);
    let Some(operator) = detect_unpaired_operator(&masked) else {
        return false;
    };
    if matches!(operator, "&" | "|") {
        return true;
    }
    let Some(slices) = split_unpaired_operands(&plain, &masked, operator) else {
        return true;
    };
    if slices.len() != 2 {
        return true;
    }
    let first = slices[0].trim();
    let second = slices[1].trim();
    !is_two_operand_controlled_comparison(first, second)
}

fn is_two_operand_controlled_comparison(first: &str, second: &str) -> bool {
    is_parenthesized_grouped_comparison_operand(first) && is_bare_bool_parameter(second)
}

fn is_parenthesized_grouped_comparison_operand(text: &str) -> bool {
    let mut text = text.trim();
    while let Some(rest) = text.strip_prefix('!') {
        if rest.starts_with('=') {
            return false;
        }
        text = rest.trim_start();
    }
    if !text.starts_with('(') {
        return false;
    }
    let inner = peel_balanced_outer_parens(text);
    if inner.len() == text.len() {
        return false;
    }
    let masked = mask_comments_and_strings(inner);
    COMPARISONS.iter().any(|op| masked.contains(op))
}

fn is_bare_bool_parameter(text: &str) -> bool {
    let text = text.trim();
    !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

pub(in crate::analysis::classify) fn unpaired_return_expression(
    function: &str,
    probe_expression: &str,
) -> String {
    owner_body_tail(function)
        .filter(|tail| unpaired_operator(&mask_comments_and_strings(tail)).is_some())
        .unwrap_or_else(|| probe_expression.to_string())
}

pub(in crate::analysis::classify) fn unpaired_before_expression(
    expression: &str,
    after_fragment: Option<&str>,
    before_fragment: &str,
) -> String {
    if unpaired_tail_text(before_fragment) == unpaired_tail_text(expression) {
        return before_fragment.to_string();
    }
    if let Some(after_fragment) = after_fragment.filter(|fragment| !fragment.is_empty()) {
        // Replace only a token-sized `before`/`after` pair inside `expression`.
        // When `probe.before` is the whole old expression, swapping the
        // short `after` token would splice the full before text into the
        // middle of `(x >= 100 && f)` (#22257).
        let token_swap = before_fragment.len() <= after_fragment.len().saturating_add(4);
        if token_swap && expression.contains(after_fragment) {
            return expression.replacen(after_fragment, before_fragment, 1);
        }
    }
    before_fragment.to_string()
}

fn detect_unpaired_operator(masked: &str) -> Option<&'static str> {
    if top_level_operands(masked, "&&").is_some_and(|operands| operands.len() >= 2) {
        return Some("&&");
    }
    if top_level_operands(masked, "||").is_some_and(|operands| operands.len() >= 2) {
        return Some("||");
    }
    if top_level_has_single_operator(masked, b'&') {
        return Some("&");
    }
    if top_level_has_single_operator(masked, b'|') {
        return Some("|");
    }
    None
}

fn top_level_has_single_operator(masked: &str, operator: u8) -> bool {
    let bytes = masked.as_bytes();
    let mut depth = 0usize;
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ if depth == 0 && bytes[at] == operator => {
                if bytes.get(at + 1) == Some(&operator) {
                    at += 2;
                    continue;
                }
                return true;
            }
            _ => {}
        }
        at += 1;
    }
    false
}

fn split_unpaired_operands<'a>(
    text: &'a str,
    masked: &'a str,
    operator: &str,
) -> Option<Vec<&'a str>> {
    if operator == "&&" || operator == "||" {
        return top_level_operands(text, operator);
    }
    let op = operator.chars().next()?;
    let bytes = masked.as_bytes();
    let mut operands = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.checked_sub(1)?,
            _ if depth == 0 && bytes[at] == op as u8 => {
                if bytes.get(at + 1) == Some(&(op as u8)) {
                    at += 2;
                    continue;
                }
                operands.push(&text[start..at]);
                at += 1;
                start = at;
                continue;
            }
            _ => {}
        }
        at += 1;
    }
    if depth != 0 {
        return None;
    }
    operands.push(&text[start..]);
    Some(operands)
}

fn parse_unpaired_operand(text: &str, parameters: &[String]) -> Option<Operand> {
    let text = text.trim();
    parse_bool_group_operand(peel_balanced_outer_parens(text), parameters)
        .or_else(|| parse_grouped_operand(text, parameters))
        .or_else(|| parse_is_empty_operand(text, parameters))
}

fn parse_bool_group_operand(text: &str, parameters: &[String]) -> Option<Operand> {
    let text = text.trim();
    let masked = mask_comments_and_strings(text);
    if masked.len() != text.len() {
        return None;
    }
    let operator = match detect_unpaired_operator(&masked) {
        Some("&&") | Some("||") => detect_unpaired_operator(&masked)?,
        _ => return None,
    };
    let slices = split_unpaired_operands(text, &masked, operator)?;
    if slices.len() < 2 {
        return None;
    }
    let operands = slices
        .iter()
        .map(|slice| parse_operand(slice.trim(), parameters))
        .collect::<Option<Vec<_>>>()?;
    if !operands
        .iter()
        .all(|operand| matches!(operand.kind, OperandKind::Flag(_)))
    {
        return None;
    }
    Some(Operand {
        negations: 0,
        kind: OperandKind::Nested(Box::new(ShortCircuitTail {
            operator,
            parameters: parameters.to_vec(),
            operands,
        })),
    })
}

fn parse_is_empty_operand(text: &str, parameters: &[String]) -> Option<Operand> {
    let text = text.trim();
    for (parameter, name) in parameters.iter().enumerate() {
        if text == format!("{name}.is_empty()") {
            return Some(Operand {
                negations: 0,
                kind: OperandKind::IsEmpty(parameter),
            });
        }
    }
    None
}

fn parse_operand(text: &str, parameters: &[String]) -> Option<Operand> {
    let mut text = text.trim();
    let mut negations = 0;
    while let Some(rest) = text.strip_prefix('!') {
        if rest.starts_with('=') {
            return None;
        }
        negations += 1;
        text = rest.trim_start();
    }
    // Find the operator outside string literals, so `f == "<"` splits at
    // its `==`.
    let masked = mask_comments_and_strings(text);
    if masked.len() != text.len() {
        return None;
    }
    for operator in COMPARISONS {
        if let Some(at) = masked.find(operator) {
            // `!x == 0` is `(!x) == 0`: the `!` binds to the atom, and on an
            // integer it is a bitwise NOT. Only a bare bool parameter takes
            // a leading `!`.
            if negations > 0 {
                return None;
            }
            let left = parse_atom(&text[..at], parameters)?;
            let right = parse_atom(&text[at + operator.len()..], parameters)?;
            // `a == b` of two literals, or no parameter at all, reads nothing
            // the test chooses.
            if matches!((&left, &right), (Atom::Literal(_), Atom::Literal(_))) {
                return None;
            }
            return Some(Operand {
                negations,
                kind: OperandKind::Compare {
                    left,
                    operator,
                    right,
                },
            });
        }
    }
    let parameter = parameters.iter().position(|name| name == text)?;
    Some(Operand {
        negations,
        kind: OperandKind::Flag(parameter),
    })
}

/// [`parse_operand`], and one comparison in any number of parentheses, each
/// after any number of `!`: `!(x > 100)` is that comparison negated.
fn parse_grouped_operand(text: &str, parameters: &[String]) -> Option<Operand> {
    let mut text = text.trim();
    let mut negations = 0;
    loop {
        if let Some(mut plain) = parse_operand(text, parameters) {
            plain.negations += negations;
            return Some(plain);
        }
        while let Some(rest) = text.strip_prefix('!') {
            negations += 1;
            text = rest.trim_start();
        }
        text = text.strip_prefix('(')?.strip_suffix(')')?.trim();
    }
}

fn parse_atom(text: &str, parameters: &[String]) -> Option<Atom> {
    let text = text.trim();
    // A literal is read before the arithmetic split: a char literal like
    // `'/'` holds the operator character, and splitting it would reject the
    // operand before the literal reader (#14194 review).
    if let Some(literal) = literal_boundary(text) {
        return Value::read(&literal).map(|_| Atom::Literal(literal));
    }
    // #15030: an escape-free string literal is read by its text, before
    // the split too (`"a/b"`, `"100%"`; Devin review on #15160).
    if plain_string_body(text).is_some() {
        return Some(Atom::Literal(text.to_string()));
    }
    for operator in ['%', '/'] {
        if let Some((left, right)) = text.split_once(operator) {
            let parameter = parameters.iter().position(|name| name == left.trim())?;
            let right = right.trim();
            if !right
                .bytes()
                .all(|byte| byte.is_ascii_digit() || byte == b'_')
            {
                return None;
            }
            let divisor: i128 = right.replace('_', "").parse().ok()?;
            return (divisor != 0).then_some(Atom::Arithmetic {
                parameter,
                operator,
                divisor,
            });
        }
    }
    parameters
        .iter()
        .position(|name| name == text)
        .map(Atom::Parameter)
}

/// The text of a plain string literal `"..."` with no escape and no inner
/// quote, so its text is its value. Raw and byte strings are not read.
fn plain_string_body(text: &str) -> Option<&str> {
    let body = text.trim().strip_prefix('"')?.strip_suffix('"')?;
    (!body.contains(['\\', '"'])).then_some(body)
}

/// The owner's parameter types in declaration order, as written.
fn parameter_types(function: &str) -> Option<Vec<String>> {
    let masked = mask_comments_and_strings(function);
    let name_end = masked.find("fn ")? + 3;
    let open = name_end + masked[name_end..].find('(')?;
    let close = super::matching_close(&masked, open, b'(', b')')?;
    top_level_arguments(&function[open + 1..close])
        .into_iter()
        .filter(|parameter| !parameter.trim().is_empty())
        .map(|parameter| {
            parameter
                .split_once(':')
                .map(|(_, ty)| ty.trim().to_string())
        })
        .collect()
}

/// Whether `changed` is all the owner's body holds between its braces,
/// ignoring comments and whitespace.
fn is_whole_body(function: &str, changed: &str) -> bool {
    let masked = mask_comments_and_strings(function);
    let Some(close) = masked.rfind('}') else {
        return false;
    };
    let Some(open) = super::body_block_open(&masked) else {
        return false;
    };
    let compact = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    open < close
        && compact(&masked[open + 1..close]) == compact(&mask_comments_and_strings(changed))
}

/// The owner's parameter names, when each is a plain identifier pattern
/// and there is no `self` receiver.
fn parameter_names(function: &str) -> Option<Vec<String>> {
    let masked = mask_comments_and_strings(function);
    let name_end = masked.find("fn ")? + 3;
    let open = name_end + masked[name_end..].find('(')?;
    if masked[name_end..open].contains('<') {
        return None;
    }
    let close = super::matching_close(&masked, open, b'(', b')')?;
    let inside = masked[open + 1..close].trim();
    if inside.is_empty() {
        return None;
    }
    top_level_arguments(inside)
        .into_iter()
        .filter(|parameter| !parameter.trim().is_empty())
        .map(|parameter| {
            let (pattern, _) = parameter.split_once(':')?;
            let pattern = pattern.trim();
            (super::is_plain_identifier(pattern) && pattern != "self" && pattern != "_")
                .then(|| pattern.to_string())
        })
        .collect()
}

/// The top-level argument texts of the pinned call, which must be the only
/// call of `name` in `call_text`.
fn call_arguments(call_text: &str, name: &str) -> Option<Vec<String>> {
    if call_count(call_text, name) != 1 {
        return None;
    }
    let masked = mask_comments_and_strings(call_text);
    let open = whole_word_offsets(&masked, name)
        .into_iter()
        .map(|offset| offset + name.len())
        .find(|end| masked[*end..].starts_with('('))?;
    let close = super::matching_close(&masked, open, b'(', b')')?;
    let inside = call_text[open + 1..close].trim();
    if inside.is_empty() {
        return Some(Vec::new());
    }
    Some(top_level_arguments(inside))
}

/// One value per argument for each run of the pinned call: `None` for an
/// argument ripr cannot read on that run. A literal argument has its value
/// on every run. A name is a check helper's parameter, read at each of the
/// test's eager calls of the helper, or else a column of a constant-row
/// `for` table, read per row. `None` when the runs cannot be aligned.
fn argument_runs(
    test: &TestSummary,
    loan: Option<&HelperLoan>,
    arguments: &[String],
    call_line: usize,
    name: &str,
) -> Option<Vec<Vec<Option<String>>>> {
    enum Source {
        Literal(String),
        Column(Vec<String>),
        Unread,
    }
    let mut sources = Vec::new();
    let mut rows: Option<usize> = None;
    for argument in arguments {
        let argument = argument.trim();
        let source = if let Some(literal) = literal_boundary(argument) {
            Source::Literal(literal)
        } else if plain_string_body(argument).is_some() {
            // #15030: only a literal written at the call reads as a string;
            // table and helper columns keep the non-string subset.
            Source::Literal(argument.to_string())
        } else if super::is_plain_identifier(argument) {
            let column = match loan {
                Some(loan) => helper_column(test, loan, argument),
                None => call_offset(test, call_line, name)
                    .and_then(|at| constant_table_column_around(&test.body, argument, at)),
            };
            match column {
                Some(column) => {
                    if rows.is_some_and(|rows| rows != column.len()) {
                        return None;
                    }
                    rows = Some(column.len());
                    Source::Column(column)
                }
                None => Source::Unread,
            }
        } else {
            Source::Unread
        };
        sources.push(source);
    }
    let rows = rows.unwrap_or(1);
    Some(
        (0..rows)
            .map(|row| {
                sources
                    .iter()
                    .map(|source| match source {
                        Source::Literal(literal) => Some(literal.clone()),
                        Source::Column(column) => {
                            column.get(row).and_then(|cell| literal_boundary(cell))
                        }
                        Source::Unread => None,
                    })
                    .collect()
            })
            .collect(),
    )
}

/// The texts `parameter` of the check helper takes at each of the test's
/// eager calls of it, or `None` when any call is unreadable.
/// The byte offset in `test.body` of the owner call on absolute line
/// `call_line`, so a table column counts only for a call inside its loop.
fn call_offset(test: &TestSummary, call_line: usize, name: &str) -> Option<usize> {
    let index = call_line.checked_sub(test.start_line)?;
    let mut offset = 0;
    for (number, line) in test.body.split_inclusive('\n').enumerate() {
        if number == index {
            let column = line
                .find(&format!("{name}("))
                .unwrap_or(line.len() - line.trim_start().len());
            return Some(offset + column);
        }
        offset += line.len();
    }
    None
}

fn helper_column(test: &TestSummary, loan: &HelperLoan, parameter: &str) -> Option<Vec<String>> {
    let index = loan.parameters.iter().position(|name| name == parameter)?;
    if loan.call_lines.is_empty() {
        return None;
    }
    loan.call_lines
        .iter()
        .map(|line| {
            let text = test.body.lines().nth(line.checked_sub(test.start_line)?)?;
            call_arguments(text, &loan.name)?.get(index).cloned()
        })
        .collect()
}

#[cfg(test)]
mod tests;
