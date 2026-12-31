use crate::analysis::facts::OracleFact;
use crate::domain::{OracleKind, OracleStrength};

mod guard_join;

use super::arguments::{
    assertion_oracle_text, complete_block_body, delimited_contents_at, discarded_matcher_scrutinee,
    parenthesized_contents, starts_discarded_matcher_computation,
};
use super::classify::{
    assertion_reads_placeholder, classify_assertion, classify_assertion_with,
    classify_err_return_guard_twin, downgrade_concrete_bang_promotion, without_unfilled_expected,
};
use super::pattern_admission::LazyDecls;
use super::patterns::boolean_assertion_with_concrete_equality;
use super::patterns::{
    ExpectErrForm, contains_macro_invocation, contains_named_enum_variant, has_argument_tokens,
    is_bound_result_error_assertion, is_custom_assertion_helper,
    is_inline_unwrap_err_error_assertion, is_mock_expectation_line,
    is_side_effect_observer_assertion, is_snapshot_assertion, is_unwrap_err_bound_error_assertion,
    next_expect_err_open, without_expect_err,
};
use crate::analysis::extract::ShadowAuthority;
use crate::analysis::extract::text::extract_identifier_tokens;
use crate::analysis::extract::{delimiters_balance, group_end, mask_comments_and_strings};

pub(crate) fn extract_assertions(body: &str, start_line: usize) -> Vec<OracleFact> {
    extract_assertions_in(body, start_line, &LazyDecls::new(body))
}

pub(crate) fn extract_assertions_in(
    body: &str,
    start_line: usize,
    decls: &LazyDecls,
) -> Vec<OracleFact> {
    let bound_error_vars = unwrap_err_bound_variables(body);
    let call_results = call_result_variables(body);
    // #14810: a local the body binds only to an unfilled placeholder macro
    // (`let expected: i32 = todo!(..)`) pins no expected value, so an
    // assertion compared with it earns no strong credit.
    let scope = super::PlaceholderScope::from_body(body);
    // #3709: the dedicated guarded-Result-match scanner owns every recognized
    // `match <direct-call> { Ok.. Err.. }` statement. Skipping its start lines
    // keeps the generic statement joiner from swallowing the whole match block
    // through the `expect_` name sniff, so both adapter paths attribute the
    // shape through one authority.
    let guarded = guarded_result_match_scan(body, start_line);
    let mut out = Vec::new();
    let row_tables = RowTables::new(body);
    let mut lines = body.lines().enumerate().peekable();
    let mut guard_condition_tail: Option<(usize, String)> = None;
    while let Some((offset, line)) = lines.next() {
        let mut trimmed = line.trim().to_string();
        if let Some((end, tail)) = &guard_condition_tail {
            if start_line + offset < *end {
                continue;
            }
            if start_line + offset == *end {
                trimmed.clone_from(tail);
            }
        }
        if guarded.match_start_lines.contains(&(start_line + offset)) {
            continue;
        }
        // #7878: a row wholly inside a block comment or string literal opened
        // on an earlier row is not live code, though alone it reads as Rust.
        if !row_tables.is_live(offset) {
            continue;
        }
        // Give the existing terminal-failure authority first refusal before
        // generic name admission can join or misclassify a matcher guard.
        // #3284: peek without consuming the block, preserving assertions
        // inside it; only its condition and first body statement participate.
        if (trimmed.starts_with("if ") || trimmed.starts_with("if("))
            && let Some((oracle, condition_end_line, tail)) = peeked_err_return_guard_oracle(
                &trimmed,
                lines.clone(),
                start_line + offset,
                &scope.on_line(body, offset, &trimmed),
            )
        {
            out.push(oracle);
            // A guard and another observer may share the closing header row.
            // Own the condition and failure prefix, not that entire row.
            trimmed = if start_line + offset == condition_end_line {
                tail.clone()
            } else {
                String::new()
            };
            guard_condition_tail = Some((condition_end_line, tail));
        }
        // RIPR-SPEC-0227 decision 2: `r.unwrap_err()` or `r.expect_err(..)`
        // whose value is never compared panics only when `r` is `Ok`, so it
        // observes the `Err` side. Join rustfmt-wrapped tails through the
        // first depth-0 `;` so the existing statement-start and receiver
        // gates see the whole statement (#7955).
        let mut origin = StatementOrigin::new(offset);
        if row_tables.starts_statement(offset)
            && row_tables.window_mentions_err_unwrap(offset)
            && let Some((err_facts, extra_lines, leftover)) =
                uncompared_unwrap_err_facts_opening_on_line(body, offset, start_line)
        {
            out.extend(err_facts);
            for _ in 0..extra_lines {
                let _ = lines.next();
            }
            match leftover {
                Some(rest)
                    if may_start_assertion(&rest.text)
                        || starts_discarded_matcher_computation(&rest.text) =>
                {
                    trimmed = rest.text;
                    origin = rest.origin;
                }
                _ => continue,
            }
        }
        join_wrapped_expect_comparison(&mut trimmed, &mut lines);
        if may_start_assertion(&trimmed) || starts_discarded_matcher_computation(&trimmed) {
            let admitted = may_start_assertion(&trimmed);
            if !collect_owned_observer_statement(&mut trimmed, &mut lines, admitted) {
                continue;
            }
            trimmed = without_discarded_matcher_computations(&trimmed);
            // #7878: the statement is parsed alone, so read an expect-test
            // comparison in the body's lexical context: drop the first row's
            // part still inside an earlier comment or string, and refuse a
            // comparison whose receiver is not live code or sits in a closure.
            let mut expect_comparison = false;
            if has_expect_receiver_macro(&without_whitespace(&trimmed)) {
                trimmed = row_tables.without_dead_prefix(body, &trimmed, &origin);
                if crate::analysis::syntax::ra::is_expect_test_comparison_line(&trimmed) {
                    if !row_tables.admits_expect_receiver(body, &trimmed, &origin) {
                        continue;
                    }
                    expect_comparison = true;
                }
            }
            // The expect-test parse reads comments and strings structurally;
            // masking would blank string arguments into unparsable text (#7878).
            if !is_assertion_line(&mask_comments_and_strings(&trimmed)) && !expect_comparison {
                continue;
            }
            if has_unasserted_matcher(&trimmed) {
                continue;
            }
            let preceding_lines = leading_blank_lines(&trimmed);
            trimmed = trimmed.trim().to_string();
            let mut classification = classify_assertion_with(&trimmed, decls.get());
            let placeholders = &scope.on_line(body, origin.first_row + preceding_lines, &trimmed);
            // #14882 / #20467: while an unfilled placeholder is in scope but
            // unread, keep #20467 concrete-bang promotion off the lexical fact
            // so `assert!(owner(100) == 90)` does not read strong beside a
            // stub `todo!()` sibling (#14810).
            if !placeholders.is_empty()
                && !assertion_reads_placeholder(&trimmed, placeholders)
                && boolean_assertion_with_concrete_equality(&trimmed)
            {
                classification = downgrade_concrete_bang_promotion(classification, &trimmed);
            }
            // RIPR-SPEC-0106: upgrade exact assertions on unwrap_err-bound
            // variables to ExactErrorVariant so the ErrorVariant seam can credit
            // them as a kind-matching discriminator. Constructor-payload
            // equality is classified as WholeObjectEquality before this
            // binding-aware pass, so include it here. An assertion that
            // RIPR-SPEC-0231 weakened (`assert_ne!` against a struct literal)
            // is never upgraded.
            if matches!(
                classification.kind,
                OracleKind::ExactValue | OracleKind::WholeObjectEquality
            ) && classification.strength == OracleStrength::Strong
                && (is_unwrap_err_bound_error_assertion(&trimmed, &bound_error_vars)
                    || is_inline_unwrap_err_error_assertion(&trimmed)
                    || is_bound_result_error_assertion(&trimmed, &call_results))
            {
                classification.kind = OracleKind::ExactErrorVariant;
                classification.strength = OracleStrength::Strong;
            }
            let classification = without_unfilled_expected(classification, &trimmed, placeholders);
            let observed_tokens = extract_identifier_tokens(&trimmed);
            out.push(OracleFact {
                line: start_line + origin.first_row + preceding_lines,
                text: trimmed,
                kind: classification.kind,
                strength: classification.strength,
                observed_tokens,
                ok_value_observed: None,
            });
        }
    }
    out.extend(guarded.oracles);
    // RIPR-SPEC-0231 rule 8 (#7638): a statement that never runs is no
    // oracle; the parser path applies the same reach reading.
    super::reach::retain_reached_oracles(&mut out, body, start_line);
    out.sort_by(|left, right| left.line.cmp(&right.line).then(left.text.cmp(&right.text)));
    out
}

/// Scan a function body for terminal Err-return guards and credit each
/// as its assertion twin (#3284). Used by the ra parser path, whose
/// assertion facts come from the AST — joining the guard block here
/// cannot swallow sibling assertions.
pub(crate) fn err_return_guard_oracles(
    body: &str,
    start_line: usize,
    scope: &super::PlaceholderScope,
) -> Vec<OracleFact> {
    let mut out = Vec::new();
    let mut lines = body.lines().enumerate().peekable();
    while let Some((offset, line)) = lines.next() {
        let mut trimmed = line.trim().to_string();
        let guard_line = trimmed.starts_with("if ") || trimmed.starts_with("if(");
        if guard_line
            && let Some(oracle) = err_return_guard_oracle(
                &mut trimmed,
                &mut lines,
                start_line + offset,
                &scope.on_line(body, offset, line.trim()),
            )
        {
            out.push(oracle);
        }
    }
    out
}

/// Result of the guarded-Result-match scan (#3709).
#[derive(Debug, Default)]
pub(crate) struct GuardedResultMatchScan {
    /// Oracle facts for recognized matches whose Err guards carry a
    /// recognized discriminator and terminate. Strength carries the guard's
    /// precision: strong for an exact error-variant pin, medium for a
    /// concrete downcast type pin.
    pub(crate) oracles: Vec<OracleFact>,
    /// Start lines of every recognized `match <direct-call> { Ok(..) ..,
    /// Err(..) .. }` statement — including guards too weak to credit — so
    /// callers suppress the generic statement joiners on them and this
    /// scanner stays the single authority for the shape.
    pub(crate) match_start_lines: std::collections::BTreeSet<usize>,
}

/// Scan a test body for guarded Result matches over direct callee results
/// (#3709): `match <callee>(..) { Ok(..) => .., Err(e) => <guard> }`.
///
/// Recognition is bounded and fail-closed (#3709 supported grammar). The
/// scrutinee must be a plain path call (`path::to::callee(args)`) — no
/// method receivers, no trailing `?`, no macro, no chains — so the observed
/// result is the callee's own. The block must hold at least one `Err(` arm
/// and at least one other arm: an `Ok(` arm (classic guarded match) or a
/// catch-all arm (the guarded-routing form
/// `Err(e) if <pin> => {}, rest => <loud failure>` with no `Ok` arm, as in
/// the historical `expect_response` harness). An oracle fact is emitted
/// only when every Err arm carries a recognized discriminator AND is
/// terminal under the bounded depth-0 statement grammar (see
/// `arm_terminates`): the arm's FIRST control transfer — in depth-0
/// statement order — must be UNCONDITIONALLY diverging
/// (`panic!`/`unreachable!`/`unimplemented!`/`todo!`/`bail!` covering
/// the statement, `return Err(..)`, `process::exit(<nonzero literal>)`),
/// or the
///   body-predicate failure form (`if !matches!(.., Type::Variant ..)`,
///   `if error != Type::Variant`, `if downcast..is_none()` whose block
///   diverges), or
/// - a guarded accept body (`Err(e) if <pin> => {}`): the guard must carry
///   the pin, the body must be trivial, and every catch-all arm must fail
///   loudly, so a guard miss routes to an observed failure.
///
/// Markers merely NESTED in `if`/`match`/closure blocks, `.unwrap()`/
/// `.expect()` statements, and conditional failures never terminate.
///
/// Recognized discriminators: an exact error-variant pin in binding
/// position (the arm pattern proper, a `matches!`/`assert_matches!` guard
/// or body pattern, or a guard equality whose compared operand is rooted
/// at the arm's error binding and whose other operand is a variant path)
/// ranks strong — every Err arm's pin is collected, so two arms pinning
/// two variants carry both; a bare concrete downcast pin ranks medium.
/// Pattern pins and guard pins gate the arm's SELECTION and always
/// participate; a BODY pin counts only when it participates in the arm's
/// divergence decision (#3731 review G2: a `let`-computed pin the control
/// flow never consumes does not gate the terminal statement). Each pin is
/// capped individually in the synthesized text and the join is not
/// truncated (#3731 review G4). Everything
/// else — wildcard arms, no-op arms, opaque or message-only guards, silent
/// catch-alls — emits no oracle and keeps the shape's existing weaker
/// meaning.
///
/// A same-named local `fn` or `let` binding in the test body defeats the
/// oracle for a BARE one-segment scrutinee (shared #3714 shadow
/// authority): a shadowed name is not the resolved callee, and crediting
/// it would be exactly the token-coincidence false-`exposed` family. A
/// qualified scrutinee (`helpers::parse`) cannot be shadowed by a local
/// binding and skips the defeat; its owner confirmation stays unverified
/// downstream (#3727 tracks qualified-path identity resolution).
///
/// This entry point runs the LEXICAL authority over the masked body — the
/// fallback path of the #3727 flag law. Parser-backed callers (the
/// rust-analyzer summarizer) pass their per-function facts through
/// [`guarded_result_match_scan_with_shadow_authority`] instead, so both
/// paths keep one shadow authority
/// (`analysis::extract::shadow::ShadowAuthority`).
pub(crate) fn guarded_result_match_scan(body: &str, start_line: usize) -> GuardedResultMatchScan {
    guarded_result_match_scan_with_shadow_authority(
        body,
        start_line,
        ShadowAuthority::LexicalMaskedBody,
    )
}

/// [`guarded_result_match_scan`] with the caller's shadow authority (#3727
/// Slice A): parser-backed summarizers pass
/// [`ShadowAuthority::ParserBodyFacts`] carrying the scanned function's
/// parser-produced body facts, and the lexical fallback keeps
/// [`ShadowAuthority::LexicalMaskedBody`] — byte-identical to the
/// pre-#3727 scan.
pub(crate) fn guarded_result_match_scan_with_shadow_authority(
    body: &str,
    start_line: usize,
    shadow_authority: ShadowAuthority<'_>,
) -> GuardedResultMatchScan {
    // Comments and string contents are erased before scanning so a
    // commented-out match, or an arm body mentioning `panic!` inside a
    // diagnostic string, never becomes evidence. Masking preserves the byte
    // layout, so line attribution stays exact.
    let masked = mask_comments_and_strings(body);
    let mut scan = GuardedResultMatchScan::default();
    // Byte offsets of every line start in the masked body: the parse works
    // on the remainder of the body from a candidate line so a scrutinee and
    // its block that span lines are seen whole.
    let mut line_starts = vec![0usize];
    for (index, byte) in masked.bytes().enumerate() {
        if byte == b'\n' {
            line_starts.push(index + 1);
        }
    }
    let statement_starts = next_code_offsets(&masked, &line_starts);
    for (offset, &statement_start) in statement_starts.iter().enumerate() {
        let Some(rest) = masked[statement_start..].strip_prefix("match ") else {
            continue;
        };
        let line_number = start_line + offset;
        let Some(match_shape) = parse_guarded_result_match(rest) else {
            continue;
        };
        // Shape recognized: this scanner owns the statement either way.
        scan.match_start_lines.insert(line_number);
        let Some(oracle) = guarded_match_oracle_fact(&match_shape, line_number) else {
            continue;
        };
        // A shadowed callee name is not the resolved helper (#3714 authority,
        // shared via extract::shadow): without this defeat the oracle would
        // bind a local binding's result to the owner's seam. The caller's
        // #3727 authority decides: the masked body keeps the lexical check
        // string/comment-safe, and parser-backed facts were produced from
        // real syntax so they never saw comments or strings in the first
        // place. The match's own body-relative line is the use site for the
        // positional let rule.
        // The defeat applies only to a BARE one-segment scrutinee: local
        // bindings cannot shadow an explicitly qualified path
        // (`let parse = ..` never shadows `helpers::parse`), so a shadow
        // check on the final segment would drop real evidence (#3731
        // review). Qualified-path identity resolution — including
        // imported same-named callees — stays unresolvable here and is the
        // #3727 follow-up; reveal keeps those observations unverified.
        if match_shape.path == match_shape.callee
            && shadow_authority.body_shadows_callee_at_line(&masked, &match_shape.callee, offset)
        {
            continue;
        }
        scan.oracles.push(oracle);
    }
    scan
}

/// For every line start, the offset of the first non-whitespace character at
/// or after it (the end of the text when only whitespace is left). Read from
/// the last line back, so a run of blank or masked comment lines is walked
/// once, not once per line in it.
fn next_code_offsets(masked: &str, line_starts: &[usize]) -> Vec<usize> {
    let mut offsets = vec![masked.len(); line_starts.len()];
    let mut below = masked.len();
    let mut line_end = masked.len();
    for (index, &line_start) in line_starts.iter().enumerate().rev() {
        let line = &masked[line_start..line_end];
        let indent = line.len() - line.trim_start().len();
        if indent < line.len() {
            below = line_start + indent;
        }
        offsets[index] = below;
        line_end = line_start;
    }
    offsets
}

struct GuardedMatchShape {
    /// The scrutinee's call path (`helpers::expect_response`).
    path: String,
    /// The scrutinee's final path segment — the name the oracle binds to.
    callee: String,
    /// Whether an `Ok(`-headed arm exists (classic form vs pure routing).
    has_ok_arm: bool,
    /// Total number of arms in the match block, of every head kind.
    arm_count: usize,
    /// Ok-arm pattern slices, including a trailing `if <guard>` when the
    /// arm carries one (#6673: the asserted-Err form refuses a guard).
    ok_patterns: Vec<String>,
    /// Trimmed Ok-arm bodies, one per Ok arm: the observation surface the
    /// fact's `ok_value_observed` decision reads (#3731).
    ok_bodies: Vec<String>,
    /// Err-arm pattern slices, including a trailing `if <guard>` when the
    /// arm carries one.
    err_patterns: Vec<String>,
    /// Trimmed Err-arm bodies, one per Err arm.
    err_bodies: Vec<String>,
    /// Bodies of catch-all arms (neither `Ok(`- nor `Err(`-headed): the
    /// routing targets that make guarded accept arms terminal.
    catch_all_bodies: Vec<String>,
}

/// Parse the scrutinee and arms of a match statement whose source begins
/// `match ` (the prefix is already stripped). Returns `None` for every
/// shape the bounded grammar does not own.
fn parse_guarded_result_match(rest: &str) -> Option<GuardedMatchShape> {
    // Scrutinee: everything before the match block's opening brace at
    // paren/bracket depth zero.
    let mut depth = 0i32;
    let mut brace = None;
    for (index, character) in rest.char_indices() {
        match character {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            '{' if depth == 0 => {
                brace = Some(index);
                break;
            }
            _ => {}
        }
    }
    let brace = brace?;
    let scrutinee = rest[..brace].trim();
    let block = balanced_block(&rest[brace..])?;

    // The scrutinee must be a direct path call: `<path>(<args>)` with the
    // first call's closing paren the final character. Method receivers
    // (`x.callee(..)`), chains (`callee(..).method(..)`), bare `?`
    // propagation, and macros are all rejected — the observed result must be
    // the callee's own.
    let open = scrutinee.find('(')?;
    let path = scrutinee[..open].trim();
    let path_is_plain = !path.is_empty()
        && path.chars().all(|character| {
            crate::analysis::is_name_letter(character) || character == '_' || character == ':'
        })
        && !path.contains('!')
        && path.split("::").all(|segment| !segment.is_empty());
    if !path_is_plain {
        return None;
    }
    if !call_ends_at(scrutinee, open) {
        return None;
    }
    let callee = path.rsplit("::").next()?.to_string();

    // Arms: walk arm by arm. A block body (`=> { .. }`) ends at its
    // matching close brace — the trailing comma is optional — while an
    // expression body ends at the next depth-0 comma (string/comment
    // content is masked, and patterns, guards, and non-block bodies can
    // only contain commas inside delimiters). Walking per arm keeps every
    // body free of its neighbors' text, so a loud catch-all can never make
    // a silent Err arm look terminal.
    let bytes = block.as_bytes();
    let mut arms: Vec<(String, String)> = Vec::new();
    let mut cursor = 0usize;
    while cursor < bytes.len() {
        while cursor < bytes.len() && (bytes[cursor].is_ascii_whitespace() || bytes[cursor] == b',')
        {
            cursor += 1;
        }
        if cursor >= bytes.len() {
            break;
        }
        let Some(arrow) = top_level_arrow(block, cursor) else {
            break;
        };
        let pattern = block[cursor..arrow].trim();
        let body_start = arrow + 2;
        let body_start = body_start
            + block[body_start..]
                .len()
                .saturating_sub(block[body_start..].trim_start().len());
        let body_end = if bytes.get(body_start) == Some(&b'{') {
            balanced_block(&block[body_start..])
                .map(|inner| body_start + inner.len() + 2)
                .unwrap_or(bytes.len())
        } else {
            top_level_comma(block, body_start).unwrap_or(bytes.len())
        };
        if !pattern.is_empty() {
            arms.push((
                pattern.to_string(),
                block[body_start..body_end].trim().to_string(),
            ));
        }
        cursor = body_end;
    }
    let ok_arms: Vec<(String, String)> = arms
        .iter()
        .filter(|(pattern, _)| pattern.starts_with("Ok("))
        .cloned()
        .collect();
    let err_arms: Vec<(String, String)> = arms
        .iter()
        .filter(|(pattern, _)| pattern.starts_with("Err("))
        .cloned()
        .collect();
    let catch_all_bodies: Vec<String> = arms
        .iter()
        .filter(|(pattern, _)| !pattern.starts_with("Ok(") && !pattern.starts_with("Err("))
        .map(|(_, body)| body.clone())
        .collect();
    if err_arms.is_empty() || (ok_arms.is_empty() && catch_all_bodies.is_empty()) {
        return None;
    }
    Some(GuardedMatchShape {
        path: path.to_string(),
        callee,
        has_ok_arm: !ok_arms.is_empty(),
        arm_count: arms.len(),
        ok_patterns: ok_arms.iter().map(|(pattern, _)| pattern.clone()).collect(),
        ok_bodies: ok_arms.iter().map(|(_, body)| body.clone()).collect(),
        err_patterns: err_arms
            .iter()
            .map(|(pattern, _)| pattern.clone())
            .collect(),
        err_bodies: err_arms.iter().map(|(_, body)| body.clone()).collect(),
        catch_all_bodies,
    })
}

/// The first `=>` at delimiter depth zero at or after `from`, as a byte
/// offset into `text`.
fn top_level_arrow(text: &str, from: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    for position in from..bytes.len() {
        match bytes[position] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'=' if depth == 0 && bytes.get(position + 1) == Some(&b'>') => {
                return Some(position);
            }
            _ => {}
        }
    }
    None
}

/// The first `,` at delimiter depth zero at or after `from`, as a byte
/// offset into `text`.
fn top_level_comma(text: &str, from: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    for (position, &byte) in bytes[from..].iter().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => return Some(from + position),
            _ => {}
        }
    }
    None
}

fn is_ident_byte(byte: u8) -> bool {
    (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || byte == b'_'
}

/// The closing paren of the call opening at `open` is the scrutinee's final
/// character (fail-closed against chains, `?`, and trailing operators).
fn call_ends_at(scrutinee: &str, open: usize) -> bool {
    let mut depth = 0i32;
    for (index, character) in scrutinee[open..].char_indices() {
        match character {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return open + index == scrutinee.len() - 1;
                }
            }
            _ => {}
        }
    }
    false
}

/// The balanced `{..}` block starting at `text[0]`, or `None`.
fn balanced_block(text: &str) -> Option<&str> {
    let mut depth = 0i32;
    for (index, character) in text.char_indices() {
        match character {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&text[1..index]);
                }
            }
            _ => {}
        }
    }
    None
}

/// Build the oracle fact for a recognized guarded Result match, or `None`
/// when no Err arm carries a recognized, terminating discriminator.
fn guarded_match_oracle_fact(shape: &GuardedMatchShape, line: usize) -> Option<OracleFact> {
    // RIPR-SPEC-0175 asserted-Err form (#6673): an exhaustive two-arm match
    // whose Ok arm diverges and whose Err arm is one exact equality or
    // `matches!` assertion on the arm's own error binding. The test passes
    // only when the owner returns that exact error.
    if let Some(pin) = asserted_err_arm_pin(shape) {
        return Some(guarded_match_fact(
            shape,
            line,
            truncate_chars(&pin, PIN_TEXT_MAX_CHARS),
            OracleStrength::Strong,
        ));
    }
    if let Some(pin) = accepted_err_arm_pin(shape) {
        return Some(guarded_match_fact(
            shape,
            line,
            truncate_chars(&pin, PIN_TEXT_MAX_CHARS),
            OracleStrength::Strong,
        ));
    }
    // Every Err arm must fail loudly on its own text. A guarded accept arm
    // (`Err(e) if <pin> => {}`) is terminal only when it can route: it has
    // a guard, its body is trivial, and every catch-all arm fails loudly.
    // Bodies are sliced per arm segment, so a loud catch-all can never
    // make a silent Err arm look terminal.
    let routed = !shape.catch_all_bodies.is_empty()
        && shape
            .catch_all_bodies
            .iter()
            .all(|body| arm_terminates(body));
    let all_terminal =
        shape
            .err_patterns
            .iter()
            .zip(shape.err_bodies.iter())
            .all(|(pattern, body)| {
                arm_terminates(body)
                    || (split_pattern_guard(pattern).1.is_some()
                        && arm_body_is_trivial(body)
                        && routed)
            });
    if !all_terminal {
        return None;
    }
    // Exact variant pins, one per Err arm, ALL collected (#3731 review: a
    // later Err arm's pin must not disappear behind the first arm's): the
    // arm pattern proper, a `matches!`/`assert_matches!` pattern in the
    // arm's body or its guard, or a guard equality (`==`/`!=`) whose
    // compared operand is rooted at the arm's error binding and whose other
    // operand is a variant path. Arbitrary path tokens elsewhere in a guard
    // never pin — exactness is not inferred from names. Pattern pins and
    // guard pins gate the arm's SELECTION, so they always participate; a
    // body pin counts only when it participates in the arm's divergence
    // decision (#3731 review G2: a `let`-computed pin the control flow
    // never consumes does not gate the terminal statement). EVERY Err arm
    // must carry a pin: one pinned arm beside an unpinned escape hatch is
    // not an exact result identity, and the match stays unrecognized
    // (fail-closed).
    let mut variant_pins: Vec<String> = Vec::new();
    let mut all_pinned = true;
    for (pattern_slice, body) in shape.err_patterns.iter().zip(shape.err_bodies.iter()) {
        let (pattern_proper, guard) = split_pattern_guard(pattern_slice);
        let binding = err_arm_binding_identifier(pattern_proper);
        let mut pinned = false;
        if contains_named_enum_variant(pattern_proper) {
            let pin = compact_whitespace(pattern_proper);
            if !variant_pins.contains(&pin) {
                variant_pins.push(pin);
            }
            pinned = true;
        }
        // Body candidates first, then guard candidates — the merged order
        // keeps pin selection stable — with only the body candidates gated
        // on divergence participation.
        let mut candidates = matches_guard_invocations(body)
            .into_iter()
            .map(|(at, pattern)| (Some(at), pattern))
            .collect::<Vec<_>>();
        if let Some(guard_text) = guard {
            candidates.extend(
                matches_guard_patterns(guard_text)
                    .into_iter()
                    .map(|pattern| (None, pattern)),
            );
        }
        for (body_at, candidate) in candidates {
            if !contains_named_enum_variant(&candidate) {
                continue;
            }
            if let Some(at) = body_at
                && !body_pin_participates(body, at, &candidate)
            {
                continue;
            }
            let pin = compact_whitespace(&candidate);
            if !variant_pins.contains(&pin) {
                variant_pins.push(pin);
            }
            pinned = true;
            break;
        }
        if let Some(guard) = guard
            && let Some(token) = guard_equality_variant_pin(guard, binding)
        {
            if !variant_pins.contains(&token) {
                variant_pins.push(token);
            }
            pinned = true;
        }
        if participating_downcast_invocation(body).is_some() {
            pinned = true;
        }
        if !pinned {
            all_pinned = false;
        }
    }
    if !all_pinned {
        return None;
    }
    // Concrete type pin: a downcast to a named error type without a variant.
    // Every downcast invocation in the body participates; the first OBSERVED,
    // divergence-participating one supplies the pin text (#3731 review
    // round 4, participation per G2).
    let downcast_pin = shape
        .err_bodies
        .iter()
        .find_map(|body| participating_downcast_invocation(body).map(|(_, invocation)| invocation));
    let (pin_text, strength) = if !variant_pins.is_empty() {
        // Every collected pin joins the synthesized text, so a downstream
        // seam whose changed variant equals ANY collected pin confirms
        // (reveal reads whole-word containment; repo grading re-parses the
        // pin list out of this same text). Each pin is capped individually
        // and the JOIN IS NOT TRUNCATED (#3731 review G4): an overall cap
        // dropped later variants from the synthesized text — and with them
        // from reveal/repo parsing — so a two-pin harness lost its second
        // discriminator. Long single pins still cap (see
        // `PIN_TEXT_MAX_CHARS`).
        (
            variant_pins
                .iter()
                .map(|pin| truncate_chars(pin, PIN_TEXT_MAX_CHARS))
                .collect::<Vec<_>>()
                .join(" | "),
            OracleStrength::Strong,
        )
    } else {
        // Wildcard arms, opaque predicates, and message-only diagnostics
        // stay unrecognized: exactness is never inferred from names or
        // payload text (#3709 fail-closed).
        let pin = downcast_pin?;
        (
            truncate_chars(&pin, PIN_TEXT_MAX_CHARS),
            OracleStrength::Medium,
        )
    };
    Some(guarded_match_fact(shape, line, pin_text, strength))
}

/// The synthesized guarded-match oracle fact for one recognized shape and
/// its pin text.
fn guarded_match_fact(
    shape: &GuardedMatchShape,
    line: usize,
    pin_text: String,
    strength: OracleStrength,
) -> OracleFact {
    let text = if shape.has_ok_arm {
        format!(
            "match {}(..) {{ Ok(..) => .., Err(..) => {pin_text} }}",
            shape.path
        )
    } else {
        // Guarded-routing form: the accept arm routes to a loud catch-all,
        // so the catch-all — not an `Ok` arm — closes the match.
        format!(
            "match {}(..) {{ Err(..) => {pin_text}, _ => .. }}",
            shape.path
        )
    };
    OracleFact {
        line,
        observed_tokens: extract_identifier_tokens(&text),
        kind: OracleKind::GuardedResultMatch,
        strength,
        text,
        ok_value_observed: Some(ok_arms_observe_value(&shape.ok_bodies)),
    }
}

/// The exact error pin of the RIPR-SPEC-0175 asserted-Err form (#6673):
///
/// ```text
/// match owner(..) {
///     Ok(<pattern>) => <diverges>,
///     Err(<binding>) => assert_eq!(<binding>, Type::Variant),
/// }
/// ```
///
/// Every condition is required, so the test passes exactly when the
/// owner's result is `Err(Type::Variant)`:
/// - the block holds exactly two arms, one `Ok(..)` and one `Err(..)`,
///   neither guarded — with no catch-all arm, the compiler's
///   exhaustiveness check makes both patterns irrefutable;
/// - the Ok arm terminates under the same bounded divergence grammar as a
///   terminal Err arm ([`arm_terminates`]), so a success result fails;
/// - the Err arm binds a bare identifier and its whole body is ONE
///   statement: `assert_eq!(<binding>, <unit variant path>)` in either
///   operand order (a trailing message is allowed), or
///   `assert!(matches!(<binding>, <variant pattern>))` with no `|`
///   alternation and no `if` guard in the pattern.
///
/// Anything else — a quiet Ok arm (`Ok(_) => {}`), a catch-all arm, a
/// guard, an assertion on another value, a second statement, a payload
/// variant compared by value — returns `None`, and the shape keeps its
/// existing meaning.
fn asserted_err_arm_pin(shape: &GuardedMatchShape) -> Option<String> {
    if shape.arm_count != 2
        || shape.ok_patterns.len() != 1
        || shape.ok_bodies.len() != 1
        || shape.err_patterns.len() != 1
        || shape.err_bodies.len() != 1
        || !shape.catch_all_bodies.is_empty()
    {
        return None;
    }
    if split_pattern_guard(&shape.ok_patterns[0]).1.is_some()
        || !arm_terminates(&shape.ok_bodies[0])
    {
        return None;
    }
    let (err_pattern, err_guard) = split_pattern_guard(&shape.err_patterns[0]);
    if err_guard.is_some() {
        return None;
    }
    let binding = err_arm_binding_identifier(err_pattern)?;
    let statement = single_arm_statement(&shape.err_bodies[0])?;
    if let Some(arguments) = macro_arguments(statement, "assert_eq!") {
        let (left, right) = (arguments.first()?.trim(), arguments.get(1)?.trim());
        let pin = if left == binding && is_variant_path(right) {
            right
        } else if right == binding && is_variant_path(left) {
            left
        } else {
            return None;
        };
        return Some(pin.to_string());
    }
    let arguments = macro_arguments(statement, "assert!")?;
    let inner = macro_arguments(arguments.first()?.trim(), "matches!")?;
    let [scrutinee, pattern] = inner.as_slice() else {
        return None;
    };
    if scrutinee.trim() != binding {
        return None;
    }
    let pattern = compact_whitespace(pattern.trim());
    let head: String = pattern
        .chars()
        .take_while(|character| {
            crate::analysis::is_name_letter(character) || *character == '_' || *character == ':'
        })
        .collect();
    let alternation_or_guard = pattern.contains('|') || split_pattern_guard(&pattern).1.is_some();
    (is_variant_path(&head) && !alternation_or_guard).then_some(pattern)
}

/// The exact error pin of the RIPR-SPEC-0175 accepted-Err form:
///
/// ```text
/// match owner(..) {
///     Ok(<pattern>) => <diverges>,
///     Err(Type::Variant) => {}
///     Err(other) => <diverges>,
/// }
/// ```
///
/// The test passes exactly when the owner returns `Err(Type::Variant)`,
/// because every other arm fails loudly and the compiler's exhaustiveness
/// check routes every other result to one of them. Every condition is
/// required:
/// - exactly one arm stays quiet: an unguarded `Err(<unit variant path>)`
///   whose body is trivial (`{}`), so the pin is the arm's selection
///   itself;
/// - every other arm (Ok, Err and catch-all alike) fails on every value it
///   matches ([`arm_fails_unconditionally`]: the [`arm_terminates`] grammar
///   without the body-predicate `if` form, whose pin-hit path is quiet),
///   so no second result can end the test quietly;
/// - at least one Ok or catch-all arm exists, as for every guarded match.
///
/// A second quiet arm, a guard on the accept arm, a binding or wildcard
/// (`Err(e) => {}`, `Err(_) => {}`), a payload pattern
/// (`Err(Type::Wrap(_))`), or an accept body that does anything returns
/// `None`, and the shape keeps its existing meaning.
fn accepted_err_arm_pin(shape: &GuardedMatchShape) -> Option<String> {
    let mut quiet_err = shape
        .err_patterns
        .iter()
        .zip(shape.err_bodies.iter())
        .filter(|(_, body)| !arm_fails_unconditionally(body));
    let (pattern, body) = quiet_err.next()?;
    if quiet_err.next().is_some() || !arm_body_is_trivial(body) {
        return None;
    }
    let (pattern_proper, guard) = split_pattern_guard(pattern);
    if guard.is_some() {
        return None;
    }
    let pin = pattern_proper
        .trim()
        .strip_prefix("Err(")?
        .strip_suffix(')')?
        .trim();
    if !is_variant_path(pin) {
        return None;
    }
    let others_terminate = shape
        .ok_bodies
        .iter()
        .chain(shape.catch_all_bodies.iter())
        .all(|body| arm_fails_unconditionally(body));
    others_terminate.then(|| pin.to_string())
}

/// The single statement of an arm body: an expression body, or a
/// brace-wrapped block holding exactly one non-empty top-level statement.
fn single_arm_statement(body: &str) -> Option<&str> {
    let body = body.trim();
    let inner = if body.starts_with('{') {
        let inner = balanced_block(body)?;
        if body.len() != inner.len() + 2 {
            return None;
        }
        inner
    } else {
        body
    };
    let statements: Vec<&str> = top_level_statements(inner)
        .into_iter()
        .map(str::trim)
        .filter(|statement| !statement.is_empty())
        .collect();
    let [statement] = statements.as_slice() else {
        return None;
    };
    Some(statement)
}

/// The depth-0 comma-separated arguments of `<name>(..)` when that one
/// invocation covers the whole statement; `None` otherwise.
fn macro_arguments<'a>(statement: &'a str, name: &str) -> Option<Vec<&'a str>> {
    if !invocation_covers_statement(statement, name) {
        return None;
    }
    let open = statement.find('(')?;
    let inner = statement[open + 1..].trim_end().strip_suffix(')')?;
    let mut arguments = Vec::new();
    let mut start = 0usize;
    while let Some(comma) = top_level_comma(inner, start) {
        arguments.push(&inner[start..comma]);
        start = comma + 1;
    }
    if !inner[start..].trim().is_empty() {
        arguments.push(&inner[start..]);
    }
    Some(arguments)
}

/// Whether any Ok arm of a guarded Result match observes the unwrapped
/// success value, under the bounded containment grammar (#3731 observation
/// authority, RIPR-SPEC-0175): an assertion form (`assert`, covering
/// `assert!`/`assert_eq!`/`assert_ne!`/`assert_matches!`), a `matches!`
/// invocation, an equality/inequality, or an unwrap-family inspection
/// (`.is_ok()`, `.unwrap(`, `.expect(`) anywhere in an Ok-arm body counts.
/// The bodies come from the masked source, so a string- or comment-embedded
/// marker never satisfies the rule. Bounded residuals, documented as
/// under-credit/over-credit edges of the lexical rule: (a) a payload
/// observed only OUTSIDE the arm — the match expression's own `let` binding
/// asserted in a later statement — is invisible here, so the fact reports
/// unobserved and the confirmation fails closed (parser-backed arm
/// observation rides #3727); (b) an equality on a value OTHER than the
/// unwrapped payload can satisfy the containment rule, because operand
/// resolution is exactly what the lexical view cannot do — the guard is
/// deliberately coarse and a binding-flow refinement is future work.
fn ok_arms_observe_value(ok_bodies: &[String]) -> bool {
    const OBSERVER_MARKERS: [&str; 7] = [
        "assert",
        "matches!(",
        "==",
        "!=",
        ".is_ok()",
        ".unwrap(",
        ".expect(",
    ];
    ok_bodies
        .iter()
        .any(|body| OBSERVER_MARKERS.iter().any(|marker| body.contains(marker)))
}

/// Split an arm's pattern slice into `(pattern proper, guard)`: the first
/// whole-word `if` at delimiter depth zero starts the guard (patterns
/// cannot contain `if`, and string/comment content is already masked).
fn split_pattern_guard(pattern_slice: &str) -> (&str, Option<&str>) {
    let bytes = pattern_slice.as_bytes();
    let mut depth = 0i32;
    for position in 0..bytes.len() {
        match bytes[position] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'i' if depth == 0
                && bytes.get(position + 1) == Some(&b'f')
                && (position == 0 || !is_ident_byte(bytes[position - 1]))
                && bytes
                    .get(position + 2)
                    .is_none_or(|next| !is_ident_byte(*next)) =>
            {
                return (
                    pattern_slice[..position].trim_end(),
                    Some(pattern_slice[position + 2..].trim_start()),
                );
            }
            _ => {}
        }
    }
    (pattern_slice, None)
}

/// The error binding identifier an Err arm's pattern proper introduces
/// (`Err(e)` -> `e`): the name a guard equality must reference to compare
/// THIS arm's error. Only a bare identifier (optionally `mut`/`ref`
/// prefixed) binds one — `Err(_)`, struct/tuple/`@` patterns, and variant
/// patterns introduce no binding name, and a guard equality in those arms
/// cannot pin through the binding (fail-closed).
fn err_arm_binding_identifier(pattern_proper: &str) -> Option<&str> {
    let inner = pattern_proper.trim().strip_prefix("Err(")?;
    let inner = inner.strip_suffix(')')?.trim();
    let mut tokens = inner.split_whitespace();
    let mut candidate = tokens.next()?;
    if candidate == "mut" || candidate == "ref" {
        candidate = tokens.next()?;
    }
    if tokens.next().is_some() || candidate.is_empty() || candidate == "_" {
        return None;
    }
    let is_binding = candidate
        .chars()
        .all(|character| crate::analysis::is_name_letter(character) || character == '_')
        && candidate.chars().next().is_some_and(|character| {
            crate::analysis::starts_value_name(character) || character == '_'
        });
    is_binding.then_some(candidate)
}

/// A guard equality against an error-variant path where the compared
/// operand is rooted at the arm's error binding (#3731 review F19: an
/// equality on an UNRELATED value — `config.mode == ParseError::Bad` — is
/// not a pin of the matched error). For each depth-0 `==`/`!=` site, one
/// operand must be a `Path::Variant` token and the OTHER must start with
/// the arm's binding identifier (`e`, `e.kind()`, `e.inner.field` — a
/// field/method chain rooted at the binding), in either order
/// (`e == ParseError::Bad`, `ParseError::Bad == e`). The variant path is
/// the pin; arbitrary operands and message strings never qualify.
fn guard_equality_variant_pin(guard: &str, binding: Option<&str>) -> Option<String> {
    let binding = binding?;
    let bytes = guard.as_bytes();
    let mut depth = 0i32;
    // Start of the operand that contains the next operator: moved past each
    // top-level separator (`&&`, `||`, `,`, `;`), so the left operand of a
    // later equality does not swallow an earlier conjunct.
    let mut operand_start = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b',' | b';' | b'&' | b'|' if depth == 0 => {
                // `&&`/`||` skip both operator bytes; single `&`/`|` (never
                // part of a comparison operand) skip one.
                operand_start = index
                    + if bytes.get(index + 1) == Some(&bytes[index]) {
                        2
                    } else {
                        1
                    };
            }
            b'=' | b'!' if depth == 0 && bytes.get(index + 1) == Some(&b'=') => {
                let lhs = guard[operand_start..index].trim();
                let rhs_rest = guard[index + 2..].trim_start();
                let rhs_token: String = rhs_rest
                    .chars()
                    .take_while(|character| {
                        crate::analysis::is_name_letter(character)
                            || *character == '_'
                            || *character == ':'
                    })
                    .collect();
                let lhs_token: String = lhs
                    .chars()
                    .take_while(|character| {
                        crate::analysis::is_name_letter(character)
                            || *character == '_'
                            || *character == ':'
                    })
                    .collect();
                // The variant path on the right, binding-rooted operand on
                // the left (`e.kind() == io::ErrorKind::InvalidData`).
                if is_variant_path(&rhs_token) && operand_rooted_at(lhs, binding) {
                    return Some(rhs_token);
                }
                // Mirrored order: variant path on the left
                // (`ParseError::Bad == e`).
                if is_variant_path(&lhs_token) && operand_rooted_at(rhs_rest, binding) {
                    return Some(lhs_token);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

/// Whether a comparison operand is a chain rooted at `binding`: the operand
/// starts with the binding identifier and continues only into a field or
/// method chain (`e`, `e.kind()`, `e.inner.field`) — never an unrelated
/// root (`config.mode`, `error_code`).
fn operand_rooted_at(operand: &str, binding: &str) -> bool {
    let Some(rest) = operand.trim_start().strip_prefix(binding) else {
        return false;
    };
    rest.chars()
        .next()
        .is_none_or(|character| !(crate::analysis::is_name_letter(character) || character == '_'))
}

/// A plain path token whose final segment names an enum variant
/// (`ParseError::InvalidData`, `io::ErrorKind::InvalidData`).
fn is_variant_path(token: &str) -> bool {
    !token.is_empty()
        && token.contains("::")
        && token.chars().all(|character| {
            crate::analysis::is_name_letter(character) || character == '_' || character == ':'
        })
        && token.split("::").all(|segment| !segment.is_empty())
        && token.rsplit("::").next().is_some_and(|segment| {
            segment
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_uppercase())
        })
}

/// Whether a guarded accept body is trivial (`{}`): an empty or unit arm
/// routes via its guard instead of acting.
fn arm_body_is_trivial(body: &str) -> bool {
    matches!(body.trim(), "" | "{}")
}

/// Whether a (masked) Err-arm or catch-all body terminates the failure
/// loudly (#3731 review: bounded depth-0 statement grammar, replacing
/// substring containment). The body is split into top-level statements
/// (balanced delimiters; string/comment content is already masked), and
/// the statements are scanned IN ORDER: the arm's outcome is decided by the
/// FIRST control transfer — the first statement that is a `return`/`
/// process::exit` form, or that unconditionally diverges (#3731 review F21:
/// an earlier successful return swallows everything after it, so a
/// `return Ok(..)` followed by a `panic!` is NOT terminal). The arm
/// terminates only when that first transfer diverges:
/// - a statement whose whole form is a `panic!`/`unreachable!`/
///   `unimplemented!`/`todo!`/`bail!` invocation (optionally
///   `;`-terminated),
/// - a `return Err(..)` statement — in a Result-returning test the Err
///   return IS the test failing; a bare `return`, a successful
///   `return Ok(..)` / `return ()`, and any other returned value are NOT
///   terminal (#3731 review: successful exits are not loud failures),
/// - a `process::exit(..)`/`std::process::exit(..)` statement whose
///   argument is a NONZERO integer literal (`exit(0)` and non-literal
///   arguments are not terminal), or
/// - the body-predicate failure form: a depth-0 `if <cond> { .. }`
///   statement whose condition carries the NEGATED changed-error pin and
///   whose every branch terminates (recursively under the same grammar) —
///   every depth-0 statement of the then-block and else-block diverges and
///   no successful `return` sits anywhere inside them (#3731 review G3: an
///   escape path swallows the matched error) — see
///   `condition_pins_changed_error`.
///
/// Explicitly NOT accepted: failure markers nested inside `if`/`match`/
/// closure blocks of an unpinned statement (depth > 0 — a conditional
/// `panic!` fires only when its unrelated condition holds), `.unwrap()`/
/// `.expect()` statements (the unwrapped value may be unrelated to the
/// matched error), and `assert!` forms (condition-dependent divergence).
/// Those shapes keep the match unrecognized: an arm that can return
/// normally swallows the error, and crediting it would fabricate a strong
/// discriminator (fail-closed under-credit).
fn arm_terminates(body: &str) -> bool {
    first_control_transfer_diverges(body) == Some(true)
}

/// Whether an arm fails on every value it matches. The accepted-Err form
/// needs this of every other arm, because only the accept arm's own
/// pattern may let the test pass. So the arm's whole body is ONE statement
/// that diverges under [`statement_diverges`] without the body-predicate
/// `if` form (whose pin-hit path ends the arm quietly). A body with any
/// other statement is refused, even when a later statement diverges: an
/// earlier conditional (`if skip { return Ok(()); }`) can end the arm
/// before the failure runs, and [`first_control_transfer_statement`]
/// skips such conditionals.
fn arm_fails_unconditionally(body: &str) -> bool {
    single_arm_statement(body).is_some_and(|statement| statement_diverges_with(statement, false))
}

/// The in-order walk behind [`arm_terminates`]: `Some(diverges)` is the
/// disposition of the body's FIRST control transfer; `None` when control
/// can reach the arm's end (no transfer at all — non-terminal).
fn first_control_transfer_diverges(body: &str) -> Option<bool> {
    first_control_transfer_statement(body).map(statement_diverges)
}

/// The body's FIRST control transfer in depth-0 statement order — the
/// statement that decides the body's outcome (`return`/`process::exit`
/// form, unconditionally diverging statement, or body-predicate `if`).
/// Used by [`first_control_transfer_diverges`] and by the pin-participation
/// gate, which must know whether the decisive statement consumes a
/// computed pin (#3731 review G2).
fn first_control_transfer_statement(body: &str) -> Option<&str> {
    for statement in top_level_statements(body) {
        let statement = statement.trim();
        if statement.is_empty() {
            continue;
        }
        // A segment wrapped in one balanced brace pair — a bare nested
        // block statement — transfers control exactly when one of its own
        // top-level statements does, decided by the same in-order rule.
        // (`balanced_block` treats the first byte as the opener, so the
        // leading `{` is required here; blocks that do not span the whole
        // segment, like an `if` statement's own block, fall through to the
        // forms below.)
        if statement.starts_with('{')
            && let Some(inner) = balanced_block(statement)
            && statement.len() == inner.len() + 2
        {
            if let Some(transfer) = first_control_transfer_statement(inner) {
                return Some(transfer);
            }
            continue;
        }
        if is_control_transfer_statement(statement) || statement_diverges(statement) {
            return Some(statement);
        }
    }
    None
}

/// Whether one (masked) statement is a control-transfer FORM: a `return`
/// expression (any returned value — the divergence check decides whether
/// the transfer is loud) or a `process::exit(..)` invocation covering the
/// statement. Whole-statement diverging macros are handled by
/// [`statement_diverges`] directly.
fn is_control_transfer_statement(statement: &str) -> bool {
    let bare = statement.strip_suffix(';').unwrap_or(statement).trim_end();
    if bare == "return" || bare.starts_with("return ") || bare.starts_with("return\t") {
        return true;
    }
    [
        "::std::process::exit",
        "std::process::exit",
        "process::exit",
    ]
    .iter()
    .any(|name| process_exit_covers_statement(bare, name))
}

/// The top-level (depth-0) statements of a (masked) body: split on `;` at
/// delimiter depth zero. Masked strings and comments cannot contribute
/// delimiters, and balanced braces keep block-internal `;` below depth
/// zero, so each slice is one statement (possibly empty).
fn top_level_statements(body: &str) -> Vec<&str> {
    let mut statements = Vec::new();
    let bytes = body.as_bytes();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (index, &byte) in bytes.iter().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b';' if depth == 0 => {
                statements.push(&body[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    let tail = &body[start..];
    if !tail.trim().is_empty() {
        statements.push(tail);
    }
    statements
}

/// Whether one (masked) top-level statement is UNCONDITIONALLY diverging
/// under the bounded grammar documented on [`arm_terminates`].
fn statement_diverges(statement: &str) -> bool {
    statement_diverges_with(statement, true)
}

/// [`statement_diverges`] with the body-predicate `if` form admitted only
/// when `admit_pinned_if` holds. That form fails only when its pin misses,
/// so it is loud for the arm its pin describes and quiet otherwise.
fn statement_diverges_with(statement: &str, admit_pinned_if: bool) -> bool {
    let statement = statement.trim();
    // A segment wrapped in one balanced brace pair — the brace-wrapped arm
    // body block, or a bare nested block statement — diverges exactly when
    // one of its own top-level statements does. (`balanced_block` treats
    // the first byte as the opener, so the leading `{` is required here;
    // blocks that do not span the whole segment, like an `if` statement's
    // own block, fall through to the forms below.)
    if statement.starts_with('{')
        && let Some(inner) = balanced_block(statement)
        && statement.len() == inner.len() + 2
    {
        // The strict reading (no pinned `if`) backs the accepted-Err form,
        // where every path must fail. A nested block qualifies there only
        // as one diverging statement, so `{ if skip { return Ok(()); }
        // panic!() }` cannot borrow the later panic (CodeRabbit on #8036).
        if !admit_pinned_if {
            return single_arm_statement(statement)
                .is_some_and(|nested| statement_diverges_with(nested, false));
        }
        return top_level_statements(inner)
            .iter()
            .any(|nested| statement_diverges_with(nested, admit_pinned_if));
    }
    let statement = statement.strip_suffix(';').unwrap_or(statement).trim_end();
    if statement.is_empty() {
        return false;
    }
    // An unconditional diverging macro covering the whole statement.
    if ["panic!", "unreachable!", "unimplemented!", "todo!", "bail!"]
        .iter()
        .any(|name| invocation_covers_statement(statement, name))
    {
        return true;
    }
    // #3731 review: only `return Err(..)` is a loud failure — in a
    // Result-returning test it IS the test failing. A bare `return`, a
    // successful `return Ok(..)` / `return ()`, and any other returned
    // value end the arm normally and swallow the matched error, so they
    // are not terminal (a trailing `;` was already stripped; the whole-
    // word boundary keeps `returned_x` from qualifying).
    if statement == "return"
        || statement.starts_with("return ")
        || statement.starts_with("return\t")
    {
        let value = statement["return".len()..].trim_start();
        return value
            .strip_prefix("Err")
            .is_some_and(|rest| rest.starts_with('('))
            && invocation_covers_statement(value, "Err");
    }
    // #3731 review: `process::exit(..)` is a loud failure only when the
    // exit code is a NONZERO integer literal — `exit(0)` reports success,
    // and a non-literal argument is not statically a failure (fail-closed).
    if [
        "::std::process::exit",
        "std::process::exit",
        "process::exit",
    ]
    .iter()
    .any(|name| nonzero_process_exit_covers_statement(statement, name))
    {
        return true;
    }
    // The body-predicate failure form: the if statement IS the
    // discriminator (diverge exactly when the error misses the pin).
    admit_pinned_if && if_statement_diverges(statement)
}

/// Whether `statement` is exactly `<name>(<nonzero integer literal>)` —
/// the invocation covers the statement and its exit code is a nonzero
/// integer literal (`1`, `2`, `-1`). `exit(0)` reports success and a
/// non-literal argument is not statically a failure; both fail closed to
/// non-diverging (#3731 review).
fn nonzero_process_exit_covers_statement(statement: &str, name: &str) -> bool {
    process_exit_covers_statement(statement, name)
        && process_exit_argument(statement, name).is_some_and(|argument| {
            let digits = argument.strip_prefix('-').unwrap_or(argument);
            !digits.is_empty() && digits != "0" && digits.bytes().all(|byte| byte.is_ascii_digit())
        })
}

/// Whether `statement` is exactly `<name>(..)` — the invocation opens the
/// statement and its balanced close paren is the final character — and the
/// call's argument text when it is.
fn process_exit_covers_statement(statement: &str, name: &str) -> bool {
    process_exit_argument(statement, name).is_some()
}

fn process_exit_argument<'a>(statement: &'a str, name: &str) -> Option<&'a str> {
    let rest = statement.strip_prefix(name)?;
    let rest = rest.trim_start();
    let after_open = rest.strip_prefix('(')?;
    let mut depth = 1i32;
    for (index, byte) in after_open.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    if !after_open[index + 1..].trim().is_empty() {
                        return None;
                    }
                    return Some(after_open[..index].trim());
                }
            }
            _ => {}
        }
    }
    None
}

fn invocation_covers_statement(statement: &str, name: &str) -> bool {
    let Some(rest) = statement.strip_prefix(name) else {
        return false;
    };
    let rest = rest.trim_start();
    let Some(after_open) = rest.strip_prefix('(') else {
        return false;
    };
    let mut depth = 1i32;
    for (index, byte) in after_open.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    return after_open[index + 1..].trim().is_empty();
                }
            }
            _ => {}
        }
    }
    false
}

/// The parts of a depth-0 `if <cond> { .. } [else ..]` statement: the
/// condition, the then-block's inner text, and the `else` tail when one is
/// present. `None` for every other statement form.
struct IfParts<'a> {
    condition: &'a str,
    block: &'a str,
    else_tail: Option<&'a str>,
}

/// Split a depth-0 `if` statement into its condition, then-block, and
/// optional `else` tail (the text after the then-block's closing brace).
fn depth_zero_if_parts(statement: &str) -> Option<IfParts<'_>> {
    let rest = statement.strip_prefix("if")?;
    if rest
        .chars()
        .next()
        .is_some_and(|character| crate::analysis::is_name_letter(character) || character == '_')
    {
        return None;
    }
    let rest = rest.trim_start();
    let mut depth = 0i32;
    let mut brace = None;
    for (index, character) in rest.char_indices() {
        match character {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            '{' if depth == 0 => {
                brace = Some(index);
                break;
            }
            _ => {}
        }
    }
    let brace = brace?;
    let condition = rest[..brace].trim();
    let after = &rest[brace..];
    let block = balanced_block(after)?;
    let after_block = after[block.len() + 2..].trim_start();
    let else_tail = after_block.strip_prefix("else").filter(|tail| {
        tail.chars().next().is_none_or(|character| {
            !(crate::analysis::is_name_letter(character) || character == '_')
        })
    });
    Some(IfParts {
        condition,
        block,
        else_tail,
    })
}

/// The depth-0 `if <cond> { .. }` form of the body-predicate failure
/// grammar: the condition carries the NEGATED changed-error pin and every
/// branch terminates under the bounded grammar, so a guard miss is observed.
/// See [`if_blocks_terminate`] for the branch rule (#3731 review G3: a
/// successful return beside the panic is an escape path that swallows the
/// matched error and disqualifies the form).
fn if_statement_diverges(statement: &str) -> bool {
    let Some(parts) = depth_zero_if_parts(statement) else {
        return false;
    };
    condition_pins_changed_error(parts.condition)
        && if_blocks_terminate(parts.block, parts.else_tail)
}

/// Whether an if-form's branches terminate (#3731 review G3): EVERY depth-0
/// statement of the then-block — and of the else-block when present — must
/// diverge under [`statement_diverges`] (a log-then-panic block still ends
/// in the panic, but a successful transfer beside it does not), no
/// successful `return` may sit anywhere inside either block at any depth
/// (an escape path ends the arm without failing the test), and an
/// `else if` chain must itself terminate under the same rule — a chain that
/// can fall through ends the arm normally. An absent else does not
/// disqualify: the pin-miss branch is the observed route and the arm's own
/// first-transfer walk handles what follows the `if`.
fn if_blocks_terminate(block: &str, else_tail: Option<&str>) -> bool {
    let all_diverging = |text: &str| {
        top_level_statements(text).iter().all(|statement| {
            let statement = statement.trim();
            statement.is_empty() || statement_diverges(statement)
        })
    };
    if !all_diverging(block) || contains_successful_return(block) {
        return false;
    }
    let Some(tail) = else_tail else {
        return true;
    };
    let tail = tail.trim_start();
    if let Some(chained) = tail.strip_prefix("if")
        && chained.chars().next().is_none_or(|character| {
            !(crate::analysis::is_name_letter(character) || character == '_')
        })
    {
        // `else if` chain: the chained form must itself terminate under the
        // same grammar (its own condition must pin and its own branches
        // must hold the same rule) — fail closed otherwise.
        return if_statement_diverges(chained.trim_start());
    }
    if tail.starts_with('{')
        && let Some(else_block) = balanced_block(tail)
    {
        return all_diverging(else_block) && !contains_successful_return(else_block);
    }
    false
}

/// Whether a successful `return` — any returned value that is not `Err(..)` —
/// appears anywhere in the (masked) text at any depth (#3731 review G3):
/// inside an if-form's blocks such a return is an escape path that ends the
/// arm without failing the test. `return Err(..)` is the loud failure form
/// and does not trip the sweep. Closures are not distinguished — a
/// closure-internal `return` under-credits here, the same documented
/// residual as closure-nested failure markers.
fn contains_successful_return(text: &str) -> bool {
    const NEEDLE: &str = "return";
    let bytes = text.as_bytes();
    let mut from = 0usize;
    while let Some(relative) = text[from..].find(NEEDLE) {
        let at = from + relative;
        let after = at + NEEDLE.len();
        let whole_word = (at == 0 || !is_ident_byte(bytes[at - 1]))
            && bytes
                .get(after)
                .copied()
                .is_none_or(|byte| !is_ident_byte(byte));
        if whole_word {
            let value = text[after..].trim_start();
            if !value.starts_with("Err(") {
                return true;
            }
        }
        from = after;
    }
    false
}

/// Whether a depth-0 `if` condition carries the NEGATED changed-error pin:
/// the statement diverges exactly when the matched result's error is NOT
/// the pinned identity. Recognized forms:
/// - `!matches!(.., Type::Variant ..)` / `!assert_matches!(..)`,
/// - a depth-0 `!=` whose right-hand side is a variant path,
/// - a `.downcast[_ref|_mut]::<T>()` invocation tested with `.is_none()`.
///
/// A positive-form (`if matches!(.., V) { panic!() }`) or opaque
/// condition (`if diagnostics_enabled() { panic!() }`) never qualifies:
/// the divergence would key on an unrelated switch or fire on the pin
/// itself, not on a miss of the changed error (fail-closed under-credit).
fn condition_pins_changed_error(condition: &str) -> bool {
    for prefix in ["assert_matches!(", "matches!("] {
        let mut from = 0usize;
        while let Some(relative) = condition[from..].find(prefix) {
            let name_start = from + relative;
            let open = name_start + prefix.len() - 1;
            let negated = condition[..name_start].trim_end().ends_with('!');
            if negated
                && let Some(pattern) = slice_after_first_top_level_comma(&condition[open..])
                && contains_named_enum_variant(&pattern)
            {
                return true;
            }
            from = open + 1;
        }
    }
    let bytes = condition.as_bytes();
    let mut depth = 0i32;
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'!' if depth == 0 && bytes.get(index + 1) == Some(&b'=') => {
                let rhs = condition[index + 2..].trim_start();
                let token: String = rhs
                    .chars()
                    .take_while(|character| {
                        crate::analysis::is_name_letter(character)
                            || *character == '_'
                            || *character == ':'
                    })
                    .collect();
                if is_variant_path(&token) {
                    return true;
                }
            }
            _ => {}
        }
        index += 1;
    }
    downcast_invocation(condition).is_some() && condition.contains(".is_none()")
}

/// The pattern arguments of every `matches!`/`assert_matches!` guard in a
/// (masked) arm body: the slice after the first top-level comma.
fn matches_guard_patterns(body: &str) -> Vec<String> {
    let mut patterns = Vec::new();
    for prefix in ["matches!(", "assert_matches!("] {
        let mut from = 0usize;
        while let Some(relative) = body[from..].find(prefix) {
            let open = from + relative + prefix.len() - 1;
            if let Some(pattern) = slice_after_first_top_level_comma(&body[open..]) {
                patterns.push(pattern);
            }
            from = open + 1;
        }
    }
    patterns
}

/// The `matches!`/`assert_matches!` invocations in a (masked) arm body with
/// their byte offsets and pattern arguments, in source order. Positions let
/// the pin collector bind each body candidate to its containing statement,
/// so a computed-but-unconsumed pin can be told apart from a pin that
/// participates in the arm's divergence decision (#3731 review G2). The
/// `matches!(` substring inside `assert_matches!(` is scanned too — the
/// same double-scan [`matches_guard_patterns`] performs — so both
/// occurrences bind to the same statement and the outcome is unchanged.
fn matches_guard_invocations(body: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for prefix in ["matches!(", "assert_matches!("] {
        let mut from = 0usize;
        while let Some(relative) = body[from..].find(prefix) {
            let name_start = from + relative;
            let open = name_start + prefix.len() - 1;
            if let Some(pattern) = slice_after_first_top_level_comma(&body[open..]) {
                out.push((name_start, pattern));
            }
            from = open + 1;
        }
    }
    out.sort_by_key(|(at, _)| *at);
    out
}

/// The depth-0 statement containing byte offset `at`, as `(statement start,
/// statement)`: [`top_level_statements`] slices tile the body exactly, so
/// the offset falls in exactly one slice.
fn containing_top_level_statement(body: &str, at: usize) -> Option<(usize, &str)> {
    let mut cursor = 0usize;
    for statement in top_level_statements(body) {
        let end = cursor + statement.len();
        if at < end {
            return Some((cursor, statement));
        }
        cursor = end;
    }
    None
}

/// Whether `statement` is an `if`-headed statement (whole-word `if`).
fn is_if_statement(statement: &str) -> bool {
    statement.starts_with("if(")
        || statement.starts_with("if ")
        || statement
            .strip_prefix("if")
            .is_some_and(|rest| rest.starts_with('{'))
}

/// The variable a `let` binding head computes a pin into: the head before
/// a pin invocation contains a whole-word `let` whose binder runs to the
/// first `=`/`:` after the keyword (`let x = <pin>..`, `let ok = r.cast()..`,
/// `let typed: T = <pin>..`). `let _ =` discards and binds nothing; a head
/// with no `let` (an `if` condition, an assertion wrapper) binds nothing.
/// The LAST whole-word `let` wins, so earlier statements inside the same
/// statement window cannot shadow the binding the invocation actually
/// feeds.
fn let_binding_name(head: &str) -> Option<String> {
    const KEYWORD: &str = "let";
    let bytes = head.as_bytes();
    let mut last = None;
    let mut from = 0usize;
    while let Some(relative) = head[from..].find(KEYWORD) {
        let at = from + relative;
        let after = at + KEYWORD.len();
        let whole_word = (at == 0 || !is_ident_byte(bytes[at - 1]))
            && bytes
                .get(after)
                .is_some_and(|byte| byte.is_ascii_whitespace());
        if whole_word {
            last = Some(after);
        }
        from = at + KEYWORD.len();
    }
    let after = last?;
    let binder = &head[after..];
    let binder_end = binder.find(['=', ':']).unwrap_or(binder.len());
    let name = binder[..binder_end].trim();
    let is_name = !name.is_empty()
        && name != "_"
        && name
            .chars()
            .all(|character| crate::analysis::is_name_letter(character) || character == '_')
        && name.chars().next().is_some_and(|character| {
            crate::analysis::starts_value_name(character) || character == '_'
        });
    is_name.then(|| name.to_string())
}

/// Whether a body-computed pin participates in the arm's divergence decision
/// (#3731 review G2). `at` is the invocation's byte offset in the (masked)
/// body and `pin_text` the candidate pattern/invocation text used for the
/// condition-membership check.
///
/// A pin whose statement computes it into a variable (`let x = matches!(..);`,
/// `let ok = cast.is_ok();`) is dead computation unless it participates:
/// either (a) the pin appears inside the condition of a depth-0 `if` that
/// guards the diverging statement (the body-predicate failure form), or (b)
/// the arm's FIRST control transfer — the statement that decides the arm's
/// outcome — references the pin's binding variable (whole-word). An
/// unconsumed `let` pin does not gate the terminal statement, so a changed
/// variant cannot affect the outcome and the pin must not credit.
///
/// A pin whose statement IS the observation (an `if` condition or an
/// asserting statement) participates by construction — except when its
/// `if`-form swallows the matched error through a successful return
/// (#3731 review G3): an escape path ends the arm before any guard miss is
/// observed, so the pin does not credit.
/// The statement body behind an arm body: a brace-wrapped arm body
/// (`{ stmt; .. }` — arm bodies keep their braces through the arm split)
/// unwraps to its inner text; an expression body is its own text. The
/// participation rule walks STATEMENTS, so the wrapper must go.
fn arm_statement_body(arm_body: &str) -> &str {
    if arm_body.starts_with('{')
        && let Some(inner) = balanced_block(arm_body)
        && arm_body.len() == inner.len() + 2
    {
        return inner;
    }
    arm_body
}

fn body_pin_participates(body: &str, at: usize, pin_text: &str) -> bool {
    let Some((statement_start, statement)) = containing_top_level_statement(body, at) else {
        return true;
    };
    let head = &body[statement_start..at];
    let Some(binding) = let_binding_name(head) else {
        let statement = arm_statement_body(statement.trim());
        return !(is_if_statement(statement) && contains_successful_return(statement));
    };
    bound_pin_participates_in_divergence(body, &binding, pin_text)
}

/// The `(a)`/`(b)` participation rule for a `let`-computed pin: see
/// [`body_pin_participates`].
fn bound_pin_participates_in_divergence(body: &str, binding: &str, pin_text: &str) -> bool {
    let body = arm_statement_body(body);
    // (a) the pin appears inside the condition of a depth-0 `if` that guards
    // the diverging statement (the body-predicate failure form).
    for statement in top_level_statements(body) {
        let statement = statement.trim();
        if let Some(parts) = depth_zero_if_parts(statement)
            && if_statement_diverges(statement)
            && parts.condition.contains(pin_text)
        {
            return true;
        }
    }
    // (b) the arm's decisive statement references the pin's binding.
    if let Some(transfer) = first_control_transfer_statement(body)
        && references_whole_word(transfer, binding)
    {
        return true;
    }
    false
}

/// Whether `text` contains `token` delimited by identifier boundaries on
/// both sides (local whole-word authority for the pin-participation gate,
/// kept beside the lexical grammar it serves).
fn references_whole_word(text: &str, token: &str) -> bool {
    if token.is_empty() {
        return false;
    }
    let bytes = text.as_bytes();
    let mut from = 0usize;
    while let Some(relative) = text[from..].find(token) {
        let at = from + relative;
        let after = at + token.len();
        let whole_word = (at == 0 || !is_ident_byte(bytes[at - 1]))
            && bytes
                .get(after)
                .copied()
                .is_none_or(|byte| !is_ident_byte(byte));
        if whole_word {
            return true;
        }
        // Step by the first char's width so a non-ASCII token never leaves
        // `from` inside a multibyte char.
        from = at + token.chars().next().map_or(1, char::len_utf8);
    }
    false
}

/// Inside `text` (which starts at an opening paren), the slice after the
/// first comma at depth 1, up to the matching close paren.
fn slice_after_first_top_level_comma(text: &str) -> Option<String> {
    let mut depth = 0i32;
    let mut comma = None;
    let mut close = None;
    for (index, character) in text.char_indices() {
        match character {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(index);
                    break;
                }
            }
            // The FIRST top-level comma ends the scrutinee expression; a
            // later one (e.g. `assert_matches!(expr, Pattern, "message")`)
            // belongs to a further argument, and slicing after it would
            // return the message instead of the pattern (#3731 review).
            ',' if depth == 1 && comma.is_none() => comma = Some(index),
            _ => {}
        }
    }
    let comma = comma?;
    let close = close?;
    if comma >= close {
        return None;
    }
    Some(text[comma + 1..close].trim().to_string())
}

/// A downcast counts as a pin only when its own statement OBSERVES THE
/// CAST RESULT — the observer must bind to the invocation, not to any
/// observer token anywhere in the statement (#3731 review round 4: a
/// statement that observes ANOTHER value while the downcast result is
/// discarded no longer pins). `start` is the invocation's byte offset in
/// the (masked) body, so a repeated invocation text binds to its own
/// occurrence. Recognized observation:
/// - the text immediately after the invocation's call-closing paren
///   (whitespace skipped) starts a boolean inspection (`.is_ok()`,
///   `.is_err()`, `.is_some()`, `.is_none()`) or an observing unwrap
///   (`.expect(`, `.unwrap(` — both panic on the wrong type, so they
///   observe by construction);
/// - or the statement wraps the invocation in a whole-word
///   `matches!(`/`assert!(`/`assert_eq!(`/`assert_ne!(` macro.
///
/// `.map(`/`.map_err(` deliberately do NOT observe: they convert the value
/// without inspecting it. A discard binding (`let _ =`/
/// `let _: Type =` before the invocation) observes nothing by
/// construction. A cast whose result flows into a variable that a LATER
/// statement observes is under-credit (documented fail-closed residual;
/// parser-backed observation rides #3727).
fn downcast_statement_is_observed(body: &str, start: usize, invocation: &str) -> bool {
    let statement_start = statement_window_start(body, start);
    if is_discard_binding_head(&body[statement_start..start]) {
        return false;
    }
    if invocation_result_observed(body, start + invocation.len()) {
        return true;
    }
    ["matches!(", "assert!(", "assert_eq!(", "assert_ne!("]
        .iter()
        .any(|wrapper| statement_wraps_invocation(&body[statement_start..start], wrapper))
}

/// The start of the statement containing `start`: the position after the
/// last `;` or `}` at bracket depth zero before it. A FORWARD scan tracks
/// the real nesting depth, so brackets or nested calls before the
/// invocation cannot mis-slice the window (the reverse scan this replaced
/// compared depth zero against a nested position and could swallow
/// preceding statements — their observers must not leak into this
/// statement's window).
fn statement_window_start(body: &str, start: usize) -> usize {
    let mut window_start = 0usize;
    let mut depth = 0i32;
    for (index, character) in body[..start].char_indices() {
        match character {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' => depth -= 1,
            '}' => {
                depth -= 1;
                // A closer that lands back on depth zero ends a complete
                // block statement: the next statement starts after it.
                if depth == 0 {
                    window_start = index + 1;
                }
            }
            ';' if depth == 0 => window_start = index + 1,
            _ => {}
        }
    }
    window_start
}

/// Whether the text before an invocation is a discard binding head:
/// `let _ =` or `let _: Type =`. A discard pattern drops the value, so
/// whatever follows the invocation is never observed.
fn is_discard_binding_head(head: &str) -> bool {
    let Some(rest) = head.trim_start().strip_prefix("let ") else {
        return false;
    };
    let Some(after_pattern) = rest.strip_prefix('_') else {
        return false;
    };
    matches!(
        after_pattern.trim_start().chars().next(),
        Some('=') | Some(':')
    )
}

/// Whether the invocation's own call result is inspected: the text right
/// after the call's closing paren (whitespace skipped) must start a
/// boolean inspection or an observing unwrap. The call parens are located
/// after the turbofish's closing `>`; a shape without call parens fails
/// closed.
fn invocation_result_observed(body: &str, after_invocation: usize) -> bool {
    let rest = body[after_invocation..].trim_start();
    let Some(after_open) = rest.strip_prefix('(') else {
        return false;
    };
    let mut depth = 1i32;
    let mut close = None;
    for (index, byte) in after_open.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(index);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(close) = close else {
        return false;
    };
    let after_call = after_open[close + 1..].trim_start();
    [
        ".is_ok()",
        ".is_err()",
        ".is_some()",
        ".is_none()",
        ".expect(",
        ".unwrap(",
    ]
    .iter()
    .any(|observer| after_call.starts_with(observer))
}

/// Whether `wrapper` occurs as a whole word inside the statement window
/// before the invocation: the character before it must not continue an
/// identifier, so `debug_assert!(` (an assertion about ANOTHER value) does
/// not read as `assert!(` and `assert_matches!(` does not read as
/// `matches!(`.
fn statement_wraps_invocation(window: &str, wrapper: &str) -> bool {
    let mut from = 0usize;
    while let Some(relative) = window[from..].find(wrapper) {
        let at = from + relative;
        if at == 0 || !is_ident_byte(window.as_bytes()[at - 1]) {
            return true;
        }
        from = at + 1;
    }
    false
}

/// Every `.downcast[_ref|_mut]::<Type>()` invocation in a (masked) body,
/// in source order: the position of the leading `.` plus the invocation
/// text through the turbofish's closing `>`. ALL invocations participate
/// in pinning (#3731 review: a discarded first cast must not hide a later
/// observed one).
fn downcast_invocations(body: &str) -> Vec<(usize, String)> {
    const NEEDLE: &str = ".downcast";
    let mut out = Vec::new();
    let mut from = 0usize;
    while let Some(relative) = body[from..].find(NEEDLE) {
        let start = from + relative;
        match downcast_invocation_at(body, start) {
            Some((position, text)) => {
                out.push((position, text));
                from = position + 1;
            }
            None => {
                from = start + NEEDLE.len();
            }
        }
    }
    out
}

/// The invocation starting exactly at `start` (the leading `.`), or `None`
/// when the text there is not a recognized turbofish downcast form.
fn downcast_invocation_at(body: &str, start: usize) -> Option<(usize, String)> {
    for prefix in [".downcast_ref::<", ".downcast_mut::<", ".downcast::<"] {
        if body[start..].starts_with(prefix) {
            let turbofish_open = start + prefix.len() - 1;
            let mut depth = 0i32;
            for (index, character) in body[turbofish_open..].char_indices() {
                match character {
                    '<' => depth += 1,
                    '>' => {
                        depth -= 1;
                        if depth == 0 {
                            let end = turbofish_open + index + 1;
                            return Some((start, body[start..end].to_string()));
                        }
                    }
                    _ => {}
                }
            }
            return None;
        }
    }
    None
}

/// The first `.downcast[_ref|_mut]::<Type>()` invocation text in the body.
/// Used by the condition gate, which only asks whether a downcast appears
/// at all; pinning goes through [`observed_downcast_invocation`].
fn downcast_invocation(body: &str) -> Option<String> {
    downcast_invocations(body)
        .into_iter()
        .next()
        .map(|(_, text)| text)
}

/// The first OBSERVED, divergence-participating downcast invocation in a
/// (masked) body, as `(invocation offset, invocation text)`: every
/// invocation is considered (#3731 review — a discarded first cast no
/// longer hides a later observed one), `downcast_statement_is_observed`
/// decides observation, and a cast computed into an UNCONSUMED `let`
/// binding is skipped — it is dead computation, not a pin (#3731 review
/// G2). A cast observed directly in an `if` condition participates unless
/// that if-form swallows the matched error through a successful return
/// (#3731 review G3).
fn participating_downcast_invocation(body: &str) -> Option<(usize, String)> {
    downcast_invocations(body)
        .into_iter()
        .find(|(start, invocation)| {
            downcast_statement_is_observed(body, *start, invocation)
                && downcast_pin_participates(body, *start, invocation)
        })
}

/// The participation gate for one observed downcast invocation: see
/// [`participating_downcast_invocation`].
fn downcast_pin_participates(body: &str, start: usize, invocation: &str) -> bool {
    let Some((statement_start, statement)) = containing_top_level_statement(body, start) else {
        return true;
    };
    let head = &body[statement_start..start];
    match let_binding_name(head) {
        Some(binding) => bound_pin_participates_in_divergence(body, &binding, invocation),
        None => {
            let statement = arm_statement_body(statement.trim());
            !(is_if_statement(statement) && contains_successful_return(statement))
        }
    }
}

/// Collapse whitespace runs to single spaces (stable fact text for
/// multi-line guards).
fn compact_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for character in text.chars() {
        if character.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(character);
    }
    out
}

/// The per-pin character cap for the synthesized guarded-match pin text
/// (#3731 review G4): each variant or downcast pin is truncated
/// individually at this boundary, and the joined pin list carries NO
/// overall truncation, so a multi-pin harness keeps every later variant in
/// the fact text that reveal and repo grading parse. 80 characters covers
/// the grammar's realistic variant paths while bounding one pathological
/// pin.
const PIN_TEXT_MAX_CHARS: usize = 80;

/// Truncate to at most `max` characters without splitting one.
fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut = text
        .char_indices()
        .nth(max)
        .map(|(index, _)| index)
        .unwrap_or(text.len());
    format!("{}...", &text[..cut])
}

/// Join a guard through cloned lookahead. Only condition continuation rows
/// belong to this oracle; the real iterator retains body and sibling rows.
fn peeked_err_return_guard_oracle<'a, I>(
    line: &str,
    mut lines: std::iter::Peekable<I>,
    line_number: usize,
    placeholders: &std::collections::BTreeSet<String>,
) -> Option<(OracleFact, usize, String)>
where
    I: Iterator<Item = (usize, &'a str)>,
{
    let mut statement = line.to_string();
    guard_join::collect_terminal_guard_header(&mut statement, &mut lines);
    let oracle = terminal_err_return_guard_oracle(&statement, line_number, placeholders)?;
    let brace = guard_join::terminal_guard_body_open(&statement).ok()??;
    let condition_end_line = line_number + statement[..brace].matches('\n').count();
    let tail = guard_condition_line_tail(&statement, brace).unwrap_or_default();
    Some((oracle, condition_end_line, tail))
}

/// Locate the actual first `return Err(` tokens, preserving source offsets.
/// Whitespace/comment projection must not turn a `returnErr` call, diagnostic
/// string or preceding statement into a terminal failure prefix.
fn first_err_return_argument_open(body: &str) -> Option<usize> {
    let masked = mask_comments_and_strings(body);
    let after_return = masked.trim_start().strip_prefix("return")?;
    if !after_return.starts_with(char::is_whitespace) {
        return None;
    }
    let arguments = after_return.trim_start().strip_prefix("Err")?.trim_start();
    arguments
        .starts_with('(')
        .then_some(masked.len() - arguments.len())
}

/// The Err constructor must be the entire returned expression. Recovery
/// chains such as `Err(()).or(Ok(()))` return success and cannot establish an
/// assertion twin. Trivia may precede the statement or guard terminator.
fn terminal_err_return_end(body: &str) -> Option<usize> {
    let open = first_err_return_argument_open(body)?;
    let arguments = delimited_contents_at(body, open)?;
    let end = open + arguments.len() + 2;
    let masked = mask_comments_and_strings(body);
    matches!(masked[end..].trim_start().chars().next(), Some(';' | '}')).then_some(end)
}

/// Keep source after the recognized header row's first Err-return expression.
/// The shared delimiter helper masks trivia and strings, so payload text cannot
/// move the suffix. Body and post-guard observers retain their actual text.
fn guard_condition_line_tail(statement: &str, brace: usize) -> Option<String> {
    let body = statement[brace + 1..].lines().next()?;
    let end = terminal_err_return_end(body)?;
    let tail = body.get(end..)?;
    Some(
        tail.trim_start_matches(|character: char| {
            character.is_whitespace() || matches!(character, ';' | '}')
        })
        .to_string(),
    )
}

/// Shared by lexical guards and traversed inline-trial guard spans. The
/// actual first body statement must return Err; only the assertion twin's
/// condition determines kind, strength and observed tokens. #14882: a twin
/// that reads a local bound only to an unfilled placeholder (`placeholders`,
/// from [`placeholder_bound_variables`]) pins nothing, as the assertion
/// itself would not (#14810).
pub(crate) fn terminal_err_return_guard_oracle(
    statement: &str,
    line_number: usize,
    placeholders: &std::collections::BTreeSet<String>,
) -> Option<OracleFact> {
    let brace = guard_join::terminal_guard_body_open(statement).ok()??;
    let head = statement[..brace].trim();
    let condition = head.strip_prefix("if")?.trim();
    if condition.is_empty() {
        return None;
    }
    let twin = err_return_guard_assertion(statement)?;
    let classification =
        without_unfilled_expected(classify_err_return_guard_twin(&twin), &twin, placeholders);
    let observed_tokens = extract_identifier_tokens(condition);
    Some(OracleFact {
        line: line_number,
        text: format!("if {condition} {{ return Err(..) }}"),
        kind: classification.kind,
        strength: classification.strength,
        observed_tokens,
        ok_value_observed: None,
    })
}

/// Join a guard line's continuation and recognize the assertion twin.
fn err_return_guard_oracle<'a, I>(
    trimmed: &mut String,
    lines: &mut std::iter::Peekable<I>,
    line: usize,
    placeholders: &std::collections::BTreeSet<String>,
) -> Option<OracleFact>
where
    I: Iterator<Item = (usize, &'a str)>,
{
    guard_join::collect_terminal_guard(trimmed, lines);
    let equivalent_assertion = err_return_guard_assertion(trimmed)?;
    // #14882: lowered like the assertion twin it stands for (#14810).
    let classification = without_unfilled_expected(
        classify_err_return_guard_twin(&equivalent_assertion),
        &equivalent_assertion,
        placeholders,
    );
    let brace = guard_join::terminal_guard_body_open(trimmed).ok()??;
    let condition = trimmed[..brace].trim().strip_prefix("if")?.trim();
    let observed_tokens = extract_identifier_tokens(condition);
    Some(OracleFact {
        line,
        text: trimmed.clone(),
        kind: classification.kind,
        strength: classification.strength,
        observed_tokens,
        ok_value_observed: None,
    })
}

/// The assertion twin of a terminal Err-return guard, when the guard's
/// condition can be structurally negated (#3284).
///
/// `if <lhs> != <rhs> { return Err(...) }` is equivalent to
/// `assert!(<lhs> == <rhs>, ...)`; `if !<expr> { ... }` is equivalent to
/// `assert!(<expr>)`; a top-level `==` condition negates to `!=`. Any
/// other condition returns `None` — exactness is never inferred from
/// messages or names.
///
/// Fail-closed gates: a whole Err return must be the guard body's first
/// statement. Macro names establish no divergence authority. Quoted/commented failure text,
/// preceding statements and recovery expressions never credit. The condition
/// must not carry a top-level `&&`/`||` (a compound's correct negation is
/// not a single assert twin, so it stays unrecognized rather than
/// mis-twinned).
fn err_return_guard_assertion(line: &str) -> Option<String> {
    let brace = guard_join::terminal_guard_body_open(line).ok()??;
    let condition = line[..brace].trim().strip_prefix("if")?.trim();
    let body = &line[brace + 1..];
    terminal_err_return_end(body)?;
    if condition.is_empty() || has_top_level_boolean_operator(condition) {
        return None;
    }
    if let Some(inner) = condition.strip_prefix('!') {
        let inner = inner.trim();
        if !inner.starts_with('=') {
            let inner = parenthesized_contents(inner).unwrap_or(inner);
            return Some(format!("assert!({inner}\n)"));
        }
        return None;
    }
    // Top-level comparison: split on `==`/`!=` outside any nesting. The
    // condition retains its original operand text; mask only for boundary
    // decisions and include brace groups. char_indices keeps every slice on a
    // char boundary — a multibyte comparison operand (`✓`) must not
    // panic the byte-index arithmetic.
    let mut depth = 0usize;
    let mut split = None;
    let masked = mask_comments_and_strings(condition);
    for (index, character) in masked.char_indices() {
        let top_level_comparison =
            depth == 0 && (masked[index..].starts_with("==") || masked[index..].starts_with("!="));
        match character {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ if top_level_comparison => {
                split = Some(index);
                break;
            }
            _ => {}
        }
    }
    let at = split?;
    let (operator, rest) = if condition[at..].starts_with("!=") {
        ("!=", &condition[at + 2..])
    } else {
        ("==", &condition[at + 2..])
    };
    let lhs = condition[..at].trim();
    let rhs = rest.trim();
    if lhs.is_empty() || rhs.is_empty() {
        return None;
    }
    let negated = if operator == "!=" { "==" } else { "!=" };
    Some(format!("assert!({lhs} {negated} {rhs}\n)"))
}

/// A terminal Err-return guard's condition and its assertion twin, exactly
/// when [`err_return_guard_assertion`] establishes the twin. The owner
/// return pin (RIPR-SPEC-0197) reads the compared operands from the twin and
/// keys the guard's execution path by the condition.
pub(crate) fn err_return_guard_twin(text: &str) -> Option<(&str, String)> {
    let text = text.trim();
    let twin = err_return_guard_assertion(text)?;
    let brace = guard_join::terminal_guard_body_open(text).ok()??;
    let condition = text[..brace].trim().strip_prefix("if")?;
    // `if` must be the keyword, not the head of an identifier.
    if !condition.starts_with(char::is_whitespace) {
        return None;
    }
    Some((condition.trim(), twin))
}

/// Whether a condition carries a top-level `&&`/`||`: its
/// correct negation is not a single `assert!` twin (#3284 fail-closed).
fn has_top_level_boolean_operator(condition: &str) -> bool {
    let mut depth = 0usize;
    let masked = mask_comments_and_strings(condition);
    for (index, character) in masked.char_indices() {
        let top_level_operator =
            depth == 0 && (masked[index..].starts_with("&&") || masked[index..].starts_with("||"));
        match character {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ if top_level_operator => return true,
            _ => {}
        }
    }
    false
}

fn collect_multiline_assertion<'a, I>(statement: &mut String, lines: &mut std::iter::Peekable<I>)
where
    I: Iterator<Item = (usize, &'a str)>,
{
    while masked_group_depth(&mask_comments_and_strings(statement)) > 0 {
        let Some((_, next_line)) = lines.peek() else {
            return;
        };
        statement.push('\n');
        statement.push_str(next_line.trim());
        let _ = lines.next();
    }
}

/// #7878: rustfmt wraps `.assert_eq(..)` below an `expect![..]` receiver
/// that already balances, where ordinary collection stops. Commit the cloned
/// lookahead only when the joined statement parses as an expect-test
/// comparison, so an unrelated next statement keeps its own row.
fn join_wrapped_expect_comparison<'a, I>(statement: &mut String, lines: &mut std::iter::Peekable<I>)
where
    I: Iterator<Item = (usize, &'a str)> + Clone,
{
    let compact = without_whitespace(statement);
    if !has_expect_receiver_macro(&compact) || has_expect_comparison_method(statement) {
        return;
    }
    let mut candidate = statement.clone();
    let mut lookahead = lines.clone();
    collect_multiline_assertion(&mut candidate, &mut lookahead);
    // `expect![[` / `"w12"` / `]].assert_eq(..)` is complete once collected.
    if crate::analysis::syntax::ra::is_expect_test_comparison_line(&candidate) {
        *statement = candidate;
        *lines = lookahead;
        return;
    }
    let Some((_, next)) = lookahead.peek() else {
        return;
    };
    let next = next.trim();
    if !EXPECT_COMPARISON_METHODS
        .iter()
        .any(|method| without_whitespace(next).starts_with(method))
    {
        return;
    }
    candidate.push('\n');
    candidate.push_str(next);
    let _ = lookahead.next();
    collect_multiline_assertion(&mut candidate, &mut lookahead);
    if crate::analysis::syntax::ra::is_expect_test_comparison_line(&candidate) {
        *statement = candidate;
        *lines = lookahead;
    }
}

/// An opening block is only a collection hint. Commit cloned lookahead after
/// establishing that the first complete statement owns a discarded matcher;
/// unrelated block observers must retain the original row traversal.
fn collect_owned_observer_statement<'a, I>(
    statement: &mut String,
    lines: &mut std::iter::Peekable<I>,
    admitted_observer: bool,
) -> bool
where
    I: Iterator<Item = (usize, &'a str)> + Clone,
{
    // Joining a block reads it to its end, and each nested block asks again.
    // Only a `matches!` somewhere ahead can make the joined text a matcher.
    if !admitted_observer
        && !statement.contains("matches")
        && !lines.clone().any(|(_, row)| row.contains("matches"))
    {
        return false;
    }
    let mut candidate = statement.clone();
    let mut lookahead = lines.clone();
    collect_multiline_assertion(&mut candidate, &mut lookahead);
    if !admitted_observer {
        let masked = mask_comments_and_strings(&candidate);
        let statements = top_level_statements(&masked);
        let Some(first) = statements.first() else {
            return false;
        };
        if discarded_matcher_scrutinee(&candidate[..first.len()]).is_none() {
            return false;
        }
    }
    *statement = candidate;
    *lines = lookahead;
    true
}

/// Scan a test body for `let <var> = <expr>.unwrap_err()` and
/// `let <var> = <expr>.expect_err(...)` bindings.
///
/// Returns the set of variable names bound to unwrap_err results so
/// subsequent assertion lines can be recognized as error-variant oracles
/// (RIPR-SPEC-0106, Part A).
pub(crate) fn unwrap_err_bound_variables(body: &str) -> std::collections::BTreeSet<String> {
    let mut vars = std::collections::BTreeSet::new();
    // Split into statement-sized chunks on a depth-0 `;` or a brace so a
    // `let <ident> = <expr>.unwrap_err()` binding is recognized regardless of
    // source formatting - not only when `let` begins a trimmed source line.
    // Without this, a single-line test body (`fn t() { let e = f().unwrap_err();
    // assert_eq!(e, E::V); }`, e.g. un-rustfmt'd) hides the binding, the
    // assertion is never upgraded to ExactErrorVariant, and the seam carries a
    // contradictory `missing_discriminators` line despite being discriminated.
    // The split is depth-aware (#14810 round 3), so `f(&[1; 3]).unwrap_err()`
    // stays one statement. It runs over the masked body, like
    // [`placeholder_bound_variables`] below: a bracket inside a string or
    // comment would otherwise invert the depth and swallow the assertion that
    // follows the `;`. Masking preserves byte length and leaves the binding
    // text intact, so the collected names are the same.
    let masked = mask_comments_and_strings(body);
    for (start, end) in split_statement_ranges(&masked) {
        let stmt = &body[start..end];
        if let Some(binding) = let_binding_substring(stmt)
            && let Some(var) = extract_unwrap_err_binding(binding)
        {
            vars.insert(var);
        }
    }
    vars
}

/// Names `body` binds once, by `let <name> = <call>;`, to a call's own result
/// (#20742), so `<name>.unwrap_err()` reads the error that call returned. A
/// second `let` that mentions the name, a `mut` binding, an `Err(..)` or
/// `Ok(..)` the test builds, and an adapter that can replace the error leave
/// the name out.
pub(crate) fn call_result_variables(body: &str) -> std::collections::BTreeSet<String> {
    let masked = mask_comments_and_strings(body);
    let mut bound = std::collections::BTreeMap::<String, bool>::new();
    let mut patterns = Vec::new();
    for (start, end) in split_statement_ranges(&masked) {
        let Some(binding) = let_binding_substring(&masked[start..end]) else {
            continue;
        };
        let pattern = binding.split('=').next().unwrap_or_default();
        // Whole words, not `extract_identifier_tokens`: it drops short names
        // such as `r`.
        patterns.push(
            pattern
                .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
                .collect::<Vec<_>>(),
        );
        if let Some((name, value)) = let_binding_parts(binding) {
            let mutable = binding["let ".len()..].trim_start().starts_with("mut ");
            bound.insert(
                name.to_string(),
                !mutable && super::patterns::is_owner_call_result(value),
            );
        }
    }
    bound
        .into_iter()
        .filter(|(name, admitted)| {
            *admitted
                && patterns
                    .iter()
                    .filter(|words| words.contains(&name.as_str()))
                    .count()
                    == 1
        })
        .map(|(name, _)| name)
        .collect()
}

/// Names `body` binds in a `let` whose every visible initializer is a diverging
/// placeholder macro (`todo!`, `unimplemented!`, `unreachable!`, `panic!`).
///
/// `ripr agent stub --write` writes
/// `let expected: T = todo!("ripr: write the value ...");` and then
/// `assert_eq!(call(..), expected);`. Until the value is filled in, the
/// assertion cannot fail for a wrong result, so it pins no expected value
/// (#14810). The scan is statement-sized like [`unwrap_err_bound_variables`],
/// so a single-line body is read too.
///
/// A name is lowered only when *every* binding of it is a placeholder. A second
/// `let` of the same name to anything else drops it, and so does any other
/// binding form — a function or closure parameter, a `match` arm, a `for`
/// pattern, an `if let`/`while let` pattern, or a destructuring `let`. In each
/// of those the name holds a real value at the assertion, so the body keeps
/// today's credit (#14810 round 2).
pub(crate) fn placeholder_bound_variables(body: &str) -> std::collections::BTreeSet<String> {
    let masked = mask_comments_and_strings(body);
    let mut seen: std::collections::BTreeMap<String, bool> = std::collections::BTreeMap::new();
    for stmt in split_statements(&masked) {
        let Some(binding) = let_binding_substring(stmt) else {
            continue;
        };
        if let Some((var, initializer)) = let_binding_parts(binding) {
            let placeholder = is_diverging_placeholder(initializer);
            seen.entry(var.to_string())
                .and_modify(|every| *every = *every && placeholder)
                .or_insert(placeholder);
        } else if let Some(eq) = binding.find('=') {
            // A destructuring or let-else pattern (`let (a, b) = ..`,
            // `let Some(v) = .. else { .. }`) binds names that are not
            // placeholders.
            for name in pattern_binding_names(&binding[..eq]) {
                seen.insert(name, false);
            }
        }
    }
    for name in non_placeholder_bound_names(&masked) {
        seen.insert(name, false);
    }
    seen.into_iter()
        .filter(|(_, every)| *every)
        .map(|(var, _)| var)
        .collect()
}

/// Names `masked` binds anywhere other than a placeholder `let`: a function or
/// closure parameter, a `match` arm, a `for` pattern, or an `if let`/`while let`
/// pattern. Over-collecting is safe — it only keeps today's credit.
fn non_placeholder_bound_names(masked: &str) -> std::collections::BTreeSet<String> {
    let mut names = std::collections::BTreeSet::new();
    collect_function_parameters(masked, &mut names);
    collect_closure_parameters(masked, &mut names);
    collect_match_arm_bindings(masked, &mut names);
    collect_for_patterns(masked, &mut names);
    collect_let_chain_patterns(masked, &mut names);
    names
}

fn is_ident_char(ch: char) -> bool {
    crate::analysis::is_name_letter(ch) || ch == '_'
}

/// Identifiers a pattern binds: `Some(expected)`, `Foo { expected }`, `(a, b)`,
/// `expected`. A path segment (`Foo::Bar`) and a constructor name (`Some(`) are
/// not bindings.
fn pattern_binding_names(pattern: &str) -> std::collections::BTreeSet<String> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut names = std::collections::BTreeSet::new();
    let mut i = 0;
    while i < chars.len() {
        if !(chars[i].is_alphabetic() || chars[i] == '_') {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && is_ident_char(chars[i]) {
            i += 1;
        }
        let word: String = chars[start..i].iter().collect();
        let preceded_by_path = start >= 2 && chars[start - 1] == ':' && chars[start - 2] == ':';
        let mut j = i;
        while j < chars.len() && chars[j] == ' ' {
            j += 1;
        }
        let followed_by_ctor = j < chars.len()
            && (chars[j] == '('
                || chars[j] == '{'
                || (chars[j] == ':' && j + 1 < chars.len() && chars[j + 1] == ':'));
        let keyword = matches!(
            word.as_str(),
            "mut"
                | "ref"
                | "in"
                | "if"
                | "let"
                | "while"
                | "for"
                | "match"
                | "move"
                | "dyn"
                | "impl"
                | "as"
                | "self"
                | "Self"
                | "true"
                | "false"
                | "_"
        );
        if !preceded_by_path && !followed_by_ctor && !keyword {
            names.insert(word);
        }
    }
    names
}

fn collect_function_parameters(masked: &str, out: &mut std::collections::BTreeSet<String>) {
    let mut search = 0;
    while let Some(rel) = masked[search..].find("fn ") {
        let idx = search + rel;
        search = idx + 3;
        let prev_ok = idx == 0 || !masked[..idx].chars().next_back().is_some_and(is_ident_char);
        if !prev_ok {
            continue;
        }
        let Some(open_rel) = masked[search..].find('(') else {
            continue;
        };
        let open = search + open_rel;
        let Some(close) = matching_delimiter(masked, open, '(', ')') else {
            continue;
        };
        for param in split_top_level(&masked[open + 1..close], ',') {
            let name_part = param.split(':').next().unwrap_or("");
            out.extend(pattern_binding_names(name_part));
        }
    }
}

fn collect_closure_parameters(masked: &str, out: &mut std::collections::BTreeSet<String>) {
    let chars: Vec<char> = masked.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '|' {
            i += 1;
            continue;
        }
        let prev = chars[..i]
            .iter()
            .rev()
            .find(|ch| !ch.is_whitespace())
            .copied()
            .unwrap_or(' ');
        let after_move = i >= 5 && chars[i - 5..i - 1].iter().collect::<String>() == "move";
        let starts_closure =
            after_move || matches!(prev, '(' | ',' | '=' | '{' | ';' | '>' | '|' | ']' | '}');
        if !starts_closure {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        let mut closed = false;
        while j < chars.len() {
            let ch = chars[j];
            if ch == '|' {
                closed = true;
                break;
            }
            if !(is_ident_char(ch)
                || matches!(
                    ch,
                    ':' | '&' | '\'' | '<' | '>' | ',' | ' ' | '(' | ')' | '[' | ']'
                ))
            {
                break;
            }
            j += 1;
        }
        if !closed {
            i += 1;
            continue;
        }
        let inner: String = chars[i + 1..j].iter().collect();
        for param in split_top_level(&inner, ',') {
            let name_part = param.split(':').next().unwrap_or("");
            out.extend(pattern_binding_names(name_part));
        }
        i = j + 1;
    }
}

fn collect_match_arm_bindings(masked: &str, out: &mut std::collections::BTreeSet<String>) {
    let bytes = masked.as_bytes();
    let mut arm_start = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b';' | b'{' | b'}' | b',' => {
                arm_start = index + 1;
                index += 1;
            }
            b'=' if bytes.get(index + 1) == Some(&b'>') => {
                let pattern = masked[arm_start..index].trim();
                let pattern = pattern.split(" if ").next().unwrap_or(pattern);
                out.extend(pattern_binding_names(pattern));
                index += 2;
                arm_start = index;
            }
            _ => index += 1,
        }
    }
}

fn collect_for_patterns(masked: &str, out: &mut std::collections::BTreeSet<String>) {
    let mut search = 0;
    while let Some(rel) = masked[search..].find("for ") {
        let idx = search + rel;
        search = idx + 4;
        let prev_ok = idx == 0 || !masked[..idx].chars().next_back().is_some_and(is_ident_char);
        if !prev_ok {
            continue;
        }
        let rest = &masked[search..];
        let Some(in_rel) = rest.find(" in ") else {
            continue;
        };
        out.extend(pattern_binding_names(&rest[..in_rel]));
    }
}

fn collect_let_chain_patterns(masked: &str, out: &mut std::collections::BTreeSet<String>) {
    for keyword in ["if let ", "while let "] {
        let mut search = 0;
        while let Some(rel) = masked[search..].find(keyword) {
            let idx = search + rel;
            search = idx + keyword.len();
            let rest = &masked[search..];
            let Some(eq_rel) = rest.find('=') else {
                continue;
            };
            out.extend(pattern_binding_names(&rest[..eq_rel]));
        }
    }
}

fn matching_delimiter(text: &str, open: usize, open_ch: char, close_ch: char) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, ch) in text[open..].char_indices() {
        if ch == open_ch {
            depth += 1;
        } else if ch == close_ch {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return Some(open + offset);
            }
        }
    }
    None
}

fn split_top_level(text: &str, sep: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    for (i, ch) in text.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
        if ch == sep && depth == 0 {
            parts.push(&text[start..i]);
            start = i + ch.len_utf8();
        }
    }
    parts.push(&text[start..]);
    parts
}

/// Split a masked body into statement-sized chunks: a `;` at paren/bracket
/// depth 0, or any brace (a block boundary, which also resets the depth).
/// A `;` inside a type such as `[i32; 3]` is not a boundary, and neither is
/// a `,` or `=` inside a generic (#14810 round 3).
fn split_statements(text: &str) -> Vec<&str> {
    split_statement_ranges(text)
        .into_iter()
        .map(|(start, end)| &text[start..end])
        .collect()
}

/// [`split_statements`] as byte ranges, so a caller that splits the *masked*
/// body can still read the raw statement at the same offsets - masking
/// preserves byte length (#14810 round 3).
fn split_statement_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    for (i, ch) in text.char_indices() {
        match ch {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            '{' | '}' => {
                parts.push((start, i));
                start = i + ch.len_utf8();
                depth = 0;
            }
            ';' if depth == 0 => {
                parts.push((start, i));
                start = i + ch.len_utf8();
            }
            _ => {}
        }
    }
    parts.push((start, text.len()));
    parts
}

/// The first `=` at bracket depth 0, counting `()[]{}` and generic `<>`.
/// `->` and `=>` do not close a generic, and `<=`/`<<` do not open one, so a
/// type like `Box<dyn Iterator<Item = u8>>` yields the binding `=`, not the
/// one inside `Item = u8` (#14810 round 3).
fn find_top_level_eq(text: &str) -> Option<usize> {
    let mut depth = 0i32;
    let mut angle = 0i32;
    let mut prev: Option<char> = None;
    let mut iter = text.char_indices().peekable();
    while let Some((i, ch)) = iter.next() {
        let next = iter.peek().map(|(_, c)| *c);
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '<' => {
                let opens = next != Some('=')
                    && next != Some('<')
                    && prev.is_some_and(|p| {
                        crate::analysis::is_name_letter(p) || p == '_' || p == ':' || p == '>'
                    });
                if opens {
                    angle += 1;
                }
            }
            '>' if angle > 0 && prev != Some('-') && prev != Some('=') => angle -= 1,
            '=' if depth == 0 && angle == 0 => return Some(i),
            _ => {}
        }
        prev = Some(ch);
    }
    None
}

/// The `let` binding's `(name, initializer)` when `line` is
/// `let [mut] <ident>[: <type>] = <initializer>`.
fn let_binding_parts(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix("let ")?.trim_start();
    let rest = rest
        .strip_prefix("mut ")
        .map(str::trim_start)
        .unwrap_or(rest);
    let ident_end = rest
        .char_indices()
        .find(|(_, ch)| !crate::analysis::is_name_letter(ch) && *ch != '_')
        .map(|(i, _)| i)
        .unwrap_or(rest.len());
    if ident_end == 0 {
        return None;
    }
    let var = &rest[..ident_end];
    let after_var = rest[ident_end..].trim_start();
    // Allow an optional type annotation: `let expected: i32 = todo!(..)`.
    let after_colon = if after_var.starts_with(':') {
        let eq = find_top_level_eq(after_var)?;
        &after_var[eq..]
    } else {
        after_var
    };
    let after_eq = after_colon.strip_prefix('=')?.trim_start();
    Some((var, after_eq.trim_end_matches(';').trim_start()))
}

/// Whether `initializer` is exactly a diverging placeholder macro call, so the
/// value it would hold does not exist until a person writes it.
fn is_diverging_placeholder(initializer: &str) -> bool {
    ["todo!", "unimplemented!", "unreachable!", "panic!"]
        .iter()
        .any(|macro_name| initializer.starts_with(macro_name))
}

/// Return the slice of `stmt` starting at a `let ` token boundary (preceded by
/// start-of-chunk or a non-identifier char so `let` inside a longer identifier
/// is skipped), or `None` when the chunk has no `let` binding.
fn let_binding_substring(stmt: &str) -> Option<&str> {
    let mut search_from = 0;
    while let Some(rel) = stmt[search_from..].find("let ") {
        let idx = search_from + rel;
        let prev_ok = idx == 0
            || !stmt[..idx]
                .chars()
                .next_back()
                .is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_');
        if prev_ok {
            return Some(stmt[idx..].trim_start());
        }
        search_from = idx + 1;
    }
    None
}

/// If `line` is of the form `let <ident> = <expr>.unwrap_err()` or
/// `let <ident> = <expr>.expect_err(...)`, returns `Some(<ident>)`.
/// Otherwise returns `None`.
fn extract_unwrap_err_binding(line: &str) -> Option<String> {
    // Must start with `let `
    let rest = line.strip_prefix("let ")?.trim_start();
    // Grab the identifier (variable name)
    let ident_end = rest
        .char_indices()
        .find(|(_, ch)| !crate::analysis::is_name_letter(ch) && *ch != '_')
        .map(|(i, _)| i)
        .unwrap_or(rest.len());
    if ident_end == 0 {
        return None;
    }
    let var = &rest[..ident_end];
    let after_var = rest[ident_end..].trim_start();
    // Allow optional type annotation: `let err: MyError = ...`
    let after_colon = if after_var.starts_with(':') {
        // Skip the type annotation up to the binding `=` at depth 0. This is
        // consistency with `let_binding_parts`, not a fixed defect: the tail
        // after any `=` still ends in `.unwrap_err()`, so the return value is
        // the same either way (#14810 round 3). Comments are masked first: an
        // unbalanced `<` in a comment or a nested generic would otherwise
        // leave the angle depth open and hide the `=`. Masking preserves byte
        // length, so the index still slices `after_var`.
        let masked = crate::analysis::extract::mask::mask_comments_and_strings(after_var);
        let eq = find_top_level_eq(&masked)?;
        &after_var[eq..]
    } else {
        after_var
    };
    let after_eq = after_colon.strip_prefix('=')?.trim_start();
    // The expression must end in `.unwrap_err()` or `.expect_err(<anything>)`
    let expr = after_eq.trim_end_matches(';');
    if ends_with_unwrap_err(expr) || ends_with_expect_err(expr) {
        Some(var.to_string())
    } else {
        None
    }
}

/// Maximum extra lines a rustfmt-wrapped `unwrap_err` / `expect_err`
/// statement may span. Unclosed delimiters stop instead of swallowing a
/// later observer.
const UNWRAP_ERR_JOIN_LIMIT: usize = 16;

/// The last row of a joined error-observer scan can contain several
/// surviving statements separated by discarded ones. Map each copied part
/// back to its own original endpoint, even when another part follows it.
#[derive(Default)]
struct ProjectedRow {
    text: String,
    parts: Vec<(std::ops::Range<usize>, usize)>,
}

impl ProjectedRow {
    fn push(&mut self, statement: &str, bytes_after: usize) {
        if !self.parts.is_empty() {
            self.text.push(' ');
        }
        let start = self.text.len();
        let last_line = statement.rsplit('\n').next().unwrap_or(statement);
        self.text.push_str(last_line);
        self.parts.push((start..self.text.len(), bytes_after));
    }

    fn source_column(&self, source: &str, text: &str, column: usize) -> Option<usize> {
        let projected = self.text.strip_suffix(text)?.len() + column;
        let (part, bytes_after) = self
            .parts
            .iter()
            .find(|(part, _)| part.contains(&projected))?;
        let end = source.len().checked_sub(*bytes_after)?;
        let prefix = source.get(..end)?.strip_suffix(&self.text[part.clone()])?;
        Some(prefix.len() + (projected - part.start))
    }
}

struct StatementOrigin {
    first_row: usize,
    projected_row: Option<(usize, ProjectedRow)>,
}

impl StatementOrigin {
    fn new(first_row: usize) -> Self {
        Self {
            first_row,
            projected_row: None,
        }
    }
}

struct RemainingStatement {
    text: String,
    origin: StatementOrigin,
}

/// Uncompared `unwrap_err` / `expect_err` statements that begin on body
/// line `offset`, including rustfmt-wrapped tails and same-row siblings.
/// Extra lines are continuations of those statements, not later rows.
/// `leftover` is same-row text that is not itself an uncompared error-side
/// observer, so the generic assertion path can still read it. The caller
/// gates on [`RowTables::window_mentions_err_unwrap`] so rows that cannot
/// yield a fact skip the join and delimiter scans.
fn uncompared_unwrap_err_facts_opening_on_line(
    body: &str,
    offset: usize,
    start_line: usize,
) -> Option<(Vec<OracleFact>, usize, Option<RemainingStatement>)> {
    let (first, extra_lines, first_suffix) = take_semicolon_terminated_statement(body, offset)?;
    let suffix_line = offset.saturating_add(extra_lines);
    let mut statements = vec![(first, offset, first_suffix.len())];
    let mut suffix = first_suffix;
    while let Some((next, rest)) = first_statement_in_text(&suffix) {
        statements.push((next, suffix_line, rest.len()));
        suffix = rest;
    }
    let later = body
        .lines()
        .skip(offset.saturating_add(extra_lines).saturating_add(1))
        .collect::<Vec<_>>()
        .join("\n");
    let mut facts = Vec::new();
    let mut leftover_parts = Vec::new();
    let mut first_row = suffix_line;
    for (index, (statement, line, bytes_after)) in statements.iter().enumerate() {
        let rest = {
            let following = statements[(index + 1)..]
                .iter()
                .map(|(text, _, _)| text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let mut parts = Vec::new();
            if !following.is_empty() {
                parts.push(following);
            }
            let trailing = suffix.trim();
            if !trailing.is_empty() {
                parts.push(trailing.to_string());
            }
            if !later.is_empty() {
                parts.push(later.clone());
            }
            parts.join("\n")
        };
        if let Some(text) = uncompared_unwrap_err(statement, &rest) {
            facts.push(OracleFact {
                line: start_line + *line,
                observed_tokens: extract_identifier_tokens(&text),
                text,
                kind: OracleKind::BroadError,
                strength: OracleStrength::Weak,
                ok_value_observed: None,
            });
        } else {
            if leftover_parts.is_empty() {
                first_row = *line;
            }
            leftover_parts.push((statement.trim(), *bytes_after));
        }
    }
    let trailing = suffix.trim();
    if !trailing.is_empty() {
        leftover_parts.push((trailing, 0));
    }
    if facts.is_empty() {
        None
    } else {
        let leftover = (!leftover_parts.is_empty()).then(|| {
            let mut row = ProjectedRow::default();
            let mut text = String::new();
            for (part, bytes_after) in leftover_parts {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(part);
                row.push(part, bytes_after);
            }
            RemainingStatement {
                text,
                origin: StatementOrigin {
                    first_row,
                    projected_row: Some((suffix_line, row)),
                },
            }
        });
        Some((facts, extra_lines, leftover))
    }
}

fn first_statement_in_text(text: &str) -> Option<(String, String)> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let masked = mask_comments_and_strings(trimmed);
    let semi = depth0_semicolon_index(&masked)?;
    Some((
        trimmed[..=semi].to_string(),
        trimmed[semi + 1..].to_string(),
    ))
}

/// First semicolon-terminated statement starting at `offset`. Continues
/// onto later lines only while they are rustfmt tails of that statement,
/// and never past a new observer. Indices into the joined text match the
/// masked layout because masking preserves byte length.
fn take_semicolon_terminated_statement(
    body: &str,
    offset: usize,
) -> Option<(String, usize, String)> {
    let lines: Vec<&str> = body.lines().collect();
    let first = lines.get(offset)?.trim();
    if first.is_empty()
        || is_control_or_block_start(first)
        || !inherited_delimiter_context_allows_statement(body, offset)
    {
        return None;
    }
    let mut joined = String::new();
    for (step, raw) in lines[offset..].iter().enumerate() {
        if step >= UNWRAP_ERR_JOIN_LIMIT {
            return None;
        }
        let line = raw.trim();
        if step > 0 {
            if !is_unwrap_err_statement_continuation(&joined, line) {
                return None;
            }
            joined.push('\n');
        }
        joined.push_str(line);
        let masked = mask_comments_and_strings(&joined);
        if let Some(semi) = depth0_semicolon_index(&masked) {
            return Some((
                joined[..=semi].to_string(),
                step,
                joined[semi + 1..].to_string(),
            ));
        }
    }
    None
}

fn depth0_semicolon_index(masked: &str) -> Option<usize> {
    let mut depth = 0i32;
    for (index, byte) in masked.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b';' if depth == 0 => return Some(index),
            _ => {}
        }
    }
    None
}

fn masked_group_depth(masked: &str) -> i32 {
    let mut depth = 0i32;
    for byte in masked.bytes() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    depth
}

fn is_control_or_block_start(line: &str) -> bool {
    line.starts_with("if ")
        || line.starts_with("if(")
        || line.starts_with("match ")
        || line.starts_with("for ")
        || line.starts_with("while ")
        || line.starts_with("loop ")
        || line.starts_with("unsafe ")
        || line.starts_with('{')
}

/// Whether a new semicolon-terminated statement may start at `offset`.
/// Innermost unclosed `{` is a block body and may hold an error-side
/// extraction; unclosed `(` / `[` or a mismatched closer must not mint a
/// fact from a later `unwrap_err` tail (#7955).
fn inherited_delimiter_context_allows_statement(body: &str, offset: usize) -> bool {
    let mut stack = Vec::new();
    // Mask the whole prefix in one pass so a `)` inside a multiline
    // comment or string cannot close an earlier `(`.
    for (index, line) in mask_comments_and_strings(body).lines().enumerate() {
        if index >= offset {
            break;
        }
        if !push_masked_delimiters(line, &mut stack) {
            return false;
        }
    }
    matches!(stack.last(), None | Some(b'{'))
}

fn push_masked_delimiters(masked: &str, stack: &mut Vec<u8>) -> bool {
    for byte in masked.bytes() {
        match byte {
            b'(' | b'[' | b'{' => stack.push(byte),
            b')' | b']' | b'}' => {
                let open = match byte {
                    b')' => b'(',
                    b']' => b'[',
                    _ => b'{',
                };
                match stack.pop() {
                    Some(top) if top == open => {}
                    _ => return false,
                }
            }
            _ => {}
        }
    }
    true
}

/// Whether `next` may attach to an unfinished statement. Tails start with
/// a rustfmt wrap token, or continue an incomplete `let` binding. An
/// unclosed delimiter does not admit a later assertion, `let`, or control
/// statement, so a missing `)` cannot swallow the next observer.
fn is_unwrap_err_statement_continuation(joined_so_far: &str, next: &str) -> bool {
    if next.is_empty() {
        return true;
    }
    if next.starts_with(['.', ')', ']', '}', ',', '"', '\''])
        || next.starts_with("r#")
        || next.starts_with("r\"")
        || next.starts_with('&')
    {
        return true;
    }
    let masked = mask_comments_and_strings(joined_so_far);
    let depth = masked_group_depth(&masked);
    if depth == 0 {
        let incomplete_let = masked.trim_start().starts_with("let ") && masked.contains('=');
        return incomplete_let && !may_start_assertion(next) && !next.starts_with("let ");
    }
    !may_start_assertion(next) && !is_control_or_block_start(next) && !next.starts_with("let ")
}

/// Per-row facts about a body, computed once per scan. Asking each row
/// "does the previous non-empty line end a statement" or "does the bounded
/// window mention an error-side unwrap" by re-walking the body from its top
/// made a scan quadratic in body length: a 52,000-line Rust data file took
/// minutes (#11895).
struct RowTables {
    /// Whether the previous non-empty line before each row ends a statement
    /// (`;`, `{` or `}`); true when there is none. After `let e =` the next
    /// line is the value, not a discarded expression.
    starts_statement: Vec<bool>,
    /// `err_rows_before[i]` counts rows before `i` mentioning `unwrap_err`
    /// or `expect_err`.
    err_rows_before: Vec<usize>,
    /// Whether each row holds code outside comments and string literals, or
    /// is blank. A row wholly inside a block comment or string opened on an
    /// earlier row is not live (#7878).
    live: Vec<bool>,
    /// The whole body with comments and strings blanked, byte-aligned.
    masked: String,
    /// Byte offset where each body row starts.
    row_starts: Vec<usize>,
    /// Byte ranges `(open, close)` of each closure body brace in the masked
    /// body; an unclosed one runs to the end (#7878).
    closure_bodies: Vec<(usize, usize)>,
}

impl RowTables {
    fn new(body: &str) -> Self {
        let mut starts_statement = Vec::new();
        let mut err_rows_before = vec![0];
        let mut previous_ends_statement = true;
        for row in body.lines() {
            starts_statement.push(previous_ends_statement);
            let trimmed = row.trim();
            if !trimmed.is_empty() {
                previous_ends_statement = trimmed.ends_with([';', '{', '}']);
            }
            let mentions = row.contains("unwrap_err") || row.contains("expect_err");
            err_rows_before
                .push(err_rows_before.last().copied().unwrap_or(0) + usize::from(mentions));
        }
        let masked = mask_comments_and_strings(body);
        let live = body
            .lines()
            .zip(masked.lines())
            .map(|(row, masked_row)| row.trim().is_empty() || !masked_row.trim().is_empty())
            .collect();
        let mut row_starts = vec![0];
        row_starts.extend(
            body.match_indices('\n')
                .map(|(index, _)| index + 1)
                .filter(|start| *start < body.len()),
        );
        let closure_bodies = closure_body_spans(&masked);
        Self {
            starts_statement,
            err_rows_before,
            live,
            masked,
            row_starts,
            closure_bodies,
        }
    }

    /// The body byte where column `column` of the trimmed statement row `text`
    /// sits, when `text` ends at its recorded source boundary.
    fn body_byte(
        &self,
        body: &str,
        origin: &StatementOrigin,
        relative_row: usize,
        text: &str,
        column: usize,
    ) -> Option<usize> {
        let row = origin.first_row + relative_row;
        let start = *self.row_starts.get(row)?;
        let end = body[start..].find('\n').map_or(body.len(), |at| start + at);
        let row_text = body[start..end].trim_end();
        let text = text.trim_end();
        if column >= text.len() {
            return None;
        }
        let source_column = match &origin.projected_row {
            Some((last_row, projection)) if row == *last_row => {
                projection.source_column(row_text, text, column)?
            }
            _ => row_text.strip_suffix(text)?.len() + column,
        };
        Some(start + source_column)
    }

    /// Whether body byte `at` is code: the whole-body mask kept it.
    fn is_live_byte(&self, body: &str, at: usize) -> bool {
        let byte = body.as_bytes().get(at).copied();
        byte.is_some_and(|byte| !byte.is_ascii_whitespace())
            && self.masked.as_bytes().get(at).copied() == byte
    }

    /// `statement` (whose first row is body row `first_row`) without the part
    /// of that first row that a block comment or string opened on an earlier
    /// row still covers: `*/ expect![..].assert_eq(..)` reads from `expect`, and
    /// a comparison before `// */ code` drops out (#7878).
    fn without_dead_prefix(&self, body: &str, statement: &str, origin: &StatementOrigin) -> String {
        let (head, tail) = statement.split_once('\n').unwrap_or((statement, ""));
        let Some(start) = self.body_byte(body, origin, 0, head, 0) else {
            return statement.to_string();
        };
        if head.is_empty() || self.is_live_byte(body, start) {
            return statement.to_string();
        }
        let cut = (0..head.len())
            .find(|column| {
                head.is_char_boundary(*column) && self.is_live_byte(body, start + column)
            })
            .unwrap_or(head.len());
        let mut live = head[cut..].to_string();
        if statement.contains('\n') {
            live.push('\n');
            live.push_str(tail);
        }
        live
    }

    /// Whether some expect-test comparison `statement` holds (first row at
    /// body row `first_row`) has a receiver that is live code outside any
    /// closure, including a closure body opened on an earlier row (#7878).
    /// A receiver that cannot be placed in the body is refused.
    fn admits_expect_receiver(
        &self,
        body: &str,
        statement: &str,
        origin: &StatementOrigin,
    ) -> bool {
        crate::analysis::syntax::ra::expect_test_comparison_receiver_offsets(statement)
            .into_iter()
            .any(|offset| {
                let row = statement[..offset].matches('\n').count();
                let row_start = statement[..offset].rfind('\n').map_or(0, |at| at + 1);
                let row_end = statement[row_start..]
                    .find('\n')
                    .map_or(statement.len(), |at| row_start + at);
                let Some(at) = self.body_byte(
                    body,
                    origin,
                    row,
                    &statement[row_start..row_end],
                    offset - row_start,
                ) else {
                    return false;
                };
                self.is_live_byte(body, at)
                    && !closure_head_precedes(&self.masked[..at])
                    && !self
                        .closure_bodies
                        .iter()
                        .any(|(open, close)| *open < at && at < *close)
            })
    }

    /// Whether body line `offset` holds live code (true past the table).
    fn is_live(&self, offset: usize) -> bool {
        self.live.get(offset).copied().unwrap_or(true)
    }

    /// Whether body line `offset` starts a statement.
    fn starts_statement(&self, offset: usize) -> bool {
        self.starts_statement.get(offset).copied().unwrap_or(true)
    }

    /// Whether the bounded wrapped window opening at `offset` mentions an
    /// error-side unwrap.
    fn window_mentions_err_unwrap(&self, offset: usize) -> bool {
        let rows = self.err_rows_before.len().saturating_sub(1);
        let start = offset.min(rows);
        let end = offset.saturating_add(UNWRAP_ERR_JOIN_LIMIT).min(rows);
        self.err_rows_before[end] > self.err_rows_before[start]
    }
}

/// Whether masked text ending at a brace or expression ends a closure head:
/// `|..|` or `|..| -> Type`. A `||` boolean operator before a block also
/// matches, which only withholds credit.
fn closure_head_precedes(masked_before: &str) -> bool {
    let before = masked_before.trim_end();
    if before.ends_with('|') {
        return true;
    }
    before.rfind("->").is_some_and(|arrow| {
        !before[arrow + 2..].contains([';', '{', '}', '|'])
            && before[..arrow].trim_end().ends_with('|')
    })
}

/// The `(open, close)` byte ranges of closure body braces in `masked`; an
/// unclosed closure brace runs to the end of the text (#7878).
fn closure_body_spans(masked: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut open_braces: Vec<Option<usize>> = Vec::new();
    for (index, byte) in masked.bytes().enumerate() {
        match byte {
            b'{' => open_braces.push(closure_head_precedes(&masked[..index]).then_some(index)),
            b'}' => {
                if let Some(Some(open)) = open_braces.pop() {
                    spans.push((open, index));
                }
            }
            _ => {}
        }
    }
    spans.extend(
        open_braces
            .into_iter()
            .flatten()
            .map(|open| (open, masked.len())),
    );
    spans
}

/// RIPR-SPEC-0227 decision 2: a semicolon-terminated statement whose value
/// is `<call>.unwrap_err()` or `<call>.expect_err(..)` and is never
/// compared, returned as the oracle text (the extraction without `let` or
/// `;`). The value is uncompared when the statement discards it
/// (`f().unwrap_err();`, `let _ = ..`, `let _e = ..`) or binds a name that
/// `rest` (the body after the statement) never mentions. A binding that a
/// later assertion reads is that assertion's oracle (RIPR-SPEC-0106), not
/// a side check, and an assignment or any other statement shape is not
/// admitted.
pub(crate) fn uncompared_unwrap_err(statement: &str, rest: &str) -> Option<String> {
    let statement = statement.trim();
    let expression = statement.strip_suffix(';')?.trim_end();
    let (binding, value) = match expression.strip_prefix("let ") {
        Some(binding) => {
            let (pattern, value) = binding.split_once('=')?;
            let pattern = pattern.split(':').next()?.trim();
            let name = pattern.strip_prefix("mut ").unwrap_or(pattern).trim();
            if name.is_empty() || !name.bytes().all(is_ident_byte) {
                return None;
            }
            (Some(name), value.trim())
        }
        None => (None, expression),
    };
    let masked = mask_comments_and_strings(value);
    if masked.contains('=') || masked.contains(';') || masked.contains('{') {
        return None;
    }
    // The tail line of a multi-line statement (`    .unwrap_err();`,
    // `y).unwrap_err();`) is not the statement: its binding sits on an
    // earlier line the line scanner cannot see.
    if masked.starts_with(['.', ')', ']', '}']) || !delimiters_balance(&masked) {
        return None;
    }
    if !(ends_with_unwrap_err(value) || ends_with_expect_err(value))
        || !receiver_keeps_call_error(&masked)
    {
        return None;
    }
    let discarded =
        binding.is_none_or(|name| name.starts_with('_') || !references_whole_word(rest, name));
    discarded.then(|| value.to_string())
}

/// Whether `callee` names a called path such as `check`, `svc.check`,
/// `api::check` or `check::<u8>`, not an operator, reference or grouping.
fn is_call_path(callee: &str) -> bool {
    let callee = callee.trim();
    let bytes = callee.as_bytes();
    // `#` only as the raw-identifier prefix `r#` at the start of a segment.
    let raw_prefix_only = bytes.iter().enumerate().all(|(index, byte)| {
        *byte != b'#'
            || (index >= 1
                && bytes[index - 1] == b'r'
                && (index == 1 || !is_ident_byte(bytes[index - 2]))
                && bytes.get(index + 1).is_some_and(|next| {
                    (next.is_ascii_alphabetic() || !next.is_ascii()) || *next == b'_'
                }))
    });
    // Outside a `::<..>` turbofish, a path has no spaces, commas, angle
    // brackets or `..`: `(a < check(x))`, `(return check(x))`,
    // `(a..check(x))` and `(x::<A> < y, check(x))` group a comparison, a
    // jump, a range or a tuple, not a call.
    let mut generic_depth = 0_usize;
    let mut plain_path = !callee.contains("..");
    let mut index = 0;
    while plain_path && index < bytes.len() {
        let byte = bytes[index];
        if generic_depth == 0 {
            if bytes[index..].starts_with(b"::<") {
                generic_depth = 1;
                index += 3;
                continue;
            }
            plain_path = is_ident_byte(byte) || matches!(byte, b'.' | b':' | b'#');
        } else {
            match byte {
                b'<' => generic_depth += 1,
                b'>' => generic_depth -= 1,
                _ => {
                    plain_path =
                        is_ident_byte(byte) || matches!(byte, b':' | b',' | b' ' | b'&' | b'\'');
                }
            }
        }
        index += 1;
    }
    let plain_path = plain_path && generic_depth == 0;
    raw_prefix_only
        && plain_path
        && bytes.first().is_some_and(|b| is_ident_byte(*b))
        && bytes
            .last()
            .is_some_and(|b| is_ident_byte(*b) || *b == b'>')
}

/// Whether `.unwrap_err()` reads the error side of the statement's first
/// call. Only adapters that keep an `Ok` an `Ok` may sit between them:
/// `check(x).and(Err(E::Other)).unwrap_err()` passes whatever `check`
/// returns, and `find(x).ok_or(E).unwrap_err()` reads an `Option`.
pub(super) fn receiver_keeps_call_error(masked: &str) -> bool {
    let masked = masked.trim_end();
    let receiver = masked
        .strip_suffix(".unwrap_err()")
        .or_else(|| trailing_expect_err_receiver(masked));
    receiver.is_some_and(|receiver| keeps_call_result(receiver, 0))
}

/// Receiver of a trailing `expect_err` whose argument group closes `masked`.
/// Method form uses the expression before `.expect_err`; UFCS uses the first
/// argument of `Result::expect_err(<call>, <msg>)`.
fn trailing_expect_err_receiver(masked: &str) -> Option<&str> {
    let close = masked.len().saturating_sub(1);
    let mut search = 0;
    while let Some(found) = next_expect_err_open(masked, search) {
        if group_end(masked, found.open) == Some(close) {
            return match found.form {
                ExpectErrForm::Method => Some(&masked[..found.start]),
                // The UFCS call must be the whole statement: text before
                // `Result::` (`return `, `!`, `&`) means the value is used.
                ExpectErrForm::ResultUfcs => masked[..found.start]
                    .trim()
                    .is_empty()
                    .then(|| ufcs_expect_err_result_arg(masked, found.open, close))
                    .flatten(),
            };
        }
        search = found.open + 1;
    }
    None
}

fn ufcs_expect_err_result_arg(masked: &str, open: usize, close: usize) -> Option<&str> {
    let args = masked.get(open + 1..close)?;
    let comma = top_level_comma(args, 0)?;
    let first = args[..comma].trim();
    (!first.is_empty()).then_some(first)
}

/// Whether `expr` is a call followed only by Ok-preserving adapters. A
/// grouping `( .. )` is looked through, never skipped: its contents must
/// pass the same test, so `(check(x)).unwrap_err()` reads the call while
/// `(check(x).and(Err(..))).unwrap_err()` still reads nothing.
fn keeps_call_result(expr: &str, depth: usize) -> bool {
    const MAX_GROUPING_DEPTH: usize = 8;
    let expr = expr.trim();
    let close = if expr.starts_with('(') {
        let Some(close) = group_end(expr, 0) else {
            return false;
        };
        if depth >= MAX_GROUPING_DEPTH || !keeps_call_result(&expr[1..close], depth + 1) {
            return false;
        }
        close
    } else {
        // The first group must be a call on a plain path, not an operand
        // of `!`, `&` or an operator.
        let Some(open) = expr.find('(') else {
            return false;
        };
        if !is_call_path(&expr[..open]) {
            return false;
        }
        let Some(close) = group_end(expr, open) else {
            return false;
        };
        close
    };
    adapters_keep_ok(&expr[close + 1..])
}

/// Whether `rest` is only `.await` and Ok-preserving adapter calls.
fn adapters_keep_ok(mut rest: &str) -> bool {
    const KEEPS_OK: &[&str] = &[
        "as_deref",
        "as_mut",
        "as_ref",
        "cloned",
        "copied",
        "inspect",
        "inspect_err",
        "map",
        "map_err",
    ];
    loop {
        let rest_trimmed = rest.trim_start();
        if rest_trimmed.is_empty() {
            return true;
        }
        let Some(segment) = rest_trimmed.strip_prefix('.') else {
            return false;
        };
        let segment = segment.trim_start();
        let name_len = segment.bytes().take_while(|b| is_ident_byte(*b)).count();
        let (name, after) = segment.split_at(name_len);
        if name == "await" {
            rest = after;
            continue;
        }
        let after = after.trim_start();
        if !KEEPS_OK.contains(&name) || !after.starts_with('(') {
            return false;
        }
        let Some(close) = group_end(after, 0) else {
            return false;
        };
        rest = &after[close + 1..];
    }
}

fn ends_with_unwrap_err(expr: &str) -> bool {
    expr.trim_end().ends_with(".unwrap_err()")
}

fn ends_with_expect_err(expr: &str) -> bool {
    // `.expect_err(<message>)` or `Result::expect_err(<call>, <msg>)` whose
    // argument group closes `expr`. An empty group (`expect_err()`,
    // `expect_err( )`, `expect_err ()`) is a mock's expectation for a
    // method named `err`, not `Result::expect_err`; `without_expect_err`
    // applies the same rule, so both adapters agree on it.
    // Masking keeps byte offsets, and blanks a message's quotes, so the
    // arguments are read back from `expr` itself, by the same rule
    // `without_expect_err` applies. Optional whitespace between
    // `expect_err` and `(` is still the Result read (#7979).
    let expr = expr.trim_end();
    let masked = mask_comments_and_strings(expr);
    let masked = masked.trim_end();
    let close = masked.len().saturating_sub(1);
    let mut search = 0;
    while let Some(found) = next_expect_err_open(masked, search) {
        if group_end(masked, found.open) == Some(close) {
            return has_argument_tokens(&expr[found.open + 1..close]);
        }
        search = found.open + 1;
    }
    false
}

pub(crate) fn extract_line_scanned_oracles(body: &str, start_line: usize) -> Vec<OracleFact> {
    let mut out = Vec::new();
    let mut lines = body.lines().enumerate().peekable();
    while let Some((offset, line)) = lines.next() {
        let mut statement = line.trim().to_string();
        if !is_line_scanned_oracle(&statement) && !starts_discarded_matcher_computation(&statement)
        {
            continue;
        }
        let admitted = is_line_scanned_oracle(&statement);
        if !collect_owned_observer_statement(&mut statement, &mut lines, admitted) {
            continue;
        }
        statement = without_discarded_matcher_computations(&statement);
        if !is_line_scanned_oracle(&mask_comments_and_strings(&statement)) {
            continue;
        }
        if has_unasserted_matcher(&statement) {
            continue;
        }
        let preceding_lines = leading_blank_lines(&statement);
        statement = statement.trim().to_string();
        let classification = classify_assertion(&statement);
        out.push(OracleFact {
            line: start_line + offset + preceding_lines,
            text: statement.clone(),
            kind: classification.kind,
            strength: classification.strength,
            observed_tokens: extract_identifier_tokens(&statement),
            ok_value_observed: None,
        });
    }
    out
}

/// Other observers on the same line, or an `expect_` name inside a matcher,
/// must not admit its discarded pattern as an assertion operand (#5713).
/// Split only complete top-level statements; wrappers and failure guards stay
/// intact. A nested scrutinee assertion/unwrap retains its own observer text.
fn without_discarded_matcher_computations(text: &str) -> String {
    matcher_free_text_at_depth(text, 0)
}

const MATCHER_PROJECTION_DEPTH_LIMIT: usize = 16;

fn has_unasserted_matcher(text: &str) -> bool {
    contains_macro_invocation(&mask_comments_and_strings(text), "matches!")
        && assertion_oracle_text(text).is_none()
}

fn matcher_free_text_at_depth(text: &str, depth: usize) -> String {
    // The lexical fallback also receives parser-rejected deep source. Never
    // recreate unbounded recursion or return a favorable untouched matcher.
    if depth >= MATCHER_PROJECTION_DEPTH_LIMIT {
        return text
            .chars()
            .filter(|character| *character == '\n')
            .collect();
    }
    if let Some((body, before, after)) = complete_block_body(text) {
        let mut output = String::new();
        output.extend(std::iter::repeat_n('\n', before));
        output.push_str(&matcher_free_text_at_depth(&body, depth + 1));
        output.extend(std::iter::repeat_n('\n', after));
        return output;
    }
    let masked = mask_comments_and_strings(text);
    let mut delimiter_depth = 0usize;
    let mut start = 0usize;
    let mut output = String::new();
    for (index, character) in masked.char_indices() {
        match character {
            '(' | '[' | '{' => delimiter_depth += 1,
            ')' | ']' | '}' => delimiter_depth = delimiter_depth.saturating_sub(1),
            ';' if delimiter_depth == 0 => {
                append_matcher_free_statement(&text[start..=index], &mut output, depth);
                start = index + 1;
            }
            _ => {}
        }
    }
    append_matcher_free_statement(&text[start..], &mut output, depth);
    output
}

fn leading_blank_lines(text: &str) -> usize {
    text.chars()
        .take_while(|character| character.is_whitespace())
        .filter(|character| *character == '\n')
        .count()
}

fn append_matcher_free_statement(statement: &str, output: &mut String, depth: usize) {
    let Some((scrutinee, preceding_lines)) = discarded_matcher_scrutinee(statement) else {
        if has_unasserted_matcher(statement) {
            output.extend(statement.chars().filter(|character| *character == '\n'));
        } else {
            output.push_str(statement);
        }
        return;
    };
    let scrutinee = matcher_free_text_at_depth(&scrutinee, depth + 1);
    let masked = mask_comments_and_strings(&scrutinee);
    let asserted = assertion_oracle_text(&scrutinee).is_some();
    // Unknown compound scrutinees keep no matcher pin. Recognized asserting
    // wrappers retain their own operand projection and classification.
    let has_observer = asserted
        || (!masked.contains("matches!")
            && (masked.contains(".unwrap(")
                || masked.contains(".expect(")
                || (masked.contains('(')
                    && (is_custom_assertion_helper(&masked)
                        || is_side_effect_observer_assertion(&masked)
                        || is_mock_expectation_line(&masked)))));
    let lines = statement.bytes().filter(|byte| *byte == b'\n').count();
    let remaining_lines = if has_observer {
        output.extend(std::iter::repeat_n('\n', preceding_lines));
        output.push_str(&scrutinee);
        output.push(';');
        lines.saturating_sub(
            preceding_lines + scrutinee.bytes().filter(|byte| *byte == b'\n').count(),
        )
    } else {
        lines
    };
    output.extend(std::iter::repeat_n('\n', remaining_lines));
}

const EXPECT_COMPARISON_METHODS: [&str; 3] =
    [".assert_eq(", ".assert_debug_eq(", ".assert_json_eq("];

fn without_whitespace(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_whitespace()).collect()
}

fn has_expect_receiver_macro(compact: &str) -> bool {
    compact.contains("expect![") || compact.contains("expect_file![")
}

fn has_expect_comparison_method(statement: &str) -> bool {
    let compact = without_whitespace(&mask_comments_and_strings(statement));
    EXPECT_COMPARISON_METHODS
        .iter()
        .any(|method| compact.contains(method))
}

fn may_start_assertion(line: &str) -> bool {
    // Admission may see only the first line of a comparison. The snapshot
    // classifier checks the complete joined statement and its receiver.
    let compact = without_whitespace(line);
    let expect_comparison_start =
        has_expect_receiver_macro(&compact) && has_expect_comparison_method(line);
    expect_comparison_start || is_assertion_line(line)
}

fn is_assertion_line(line: &str) -> bool {
    line.contains("assert!")
        || line.contains("assert_eq!")
        || line.contains("assert_ne!")
        || line.contains("assert_matches!")
        // `matches!` alone is a bool computation, not a failure observer.
        // Asserting wrappers above and terminal Result guards retain their
        // own admission paths (#5713).
        || is_snapshot_assertion(line)
        || is_custom_assertion_helper(line)
        || is_side_effect_observer_assertion(line)
        || mask_comments_and_strings(&without_expect_err(line)).contains("expect_")
        || line.contains(".expect(")
        || line.contains(".unwrap(")
        || line.contains("should_panic")
        || contains_macro_invocation(line, "ensure!")
}

fn is_line_scanned_oracle(line: &str) -> bool {
    !is_function_signature(line)
        && (is_custom_assertion_helper(line)
            || is_side_effect_observer_assertion(line)
            || is_mock_expectation_line(line)
            || contains_macro_invocation(line, "ensure!"))
}

fn is_function_signature(line: &str) -> bool {
    line.contains('(') && line.contains('{') && line.split_whitespace().any(|token| token == "fn")
}

#[cfg(test)]
mod spec_0106_scan_tests;

#[cfg(test)]
mod guarded_result_match_tests;

#[cfg(test)]
mod err_guard_parity_tests;

#[cfg(test)]
mod multibyte_guard_tests;

/// RIPR-SPEC-0175 asserted-Err form (#6673): an exhaustive two-arm Result
/// match whose Ok arm diverges and whose Err arm exactly pins its binding.
#[cfg(test)]
mod asserted_err_arm_tests;

/// RIPR-SPEC-0175 accepted-Err form: one quiet `Err(Type::Variant) => {}`
/// arm with every other arm failing loudly.
#[cfg(test)]
mod accepted_err_arm_tests;

#[cfg(test)]
mod call_path_tests;

#[cfg(test)]
mod row_tables_tests;

#[cfg(test)]
mod unfilled_expected_tests;
