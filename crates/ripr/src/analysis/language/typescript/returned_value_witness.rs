//! RIPR-SPEC-0243 rule 18 converse (#16325): an exact assertion on an owner
//! call whose literal inputs make the changed `return` give a different value
//! witnesses a predicate the boundary reader cannot name.
//!
//! The boundary witness (RIPR-SPEC-0027) refuses a changed conditional that
//! adds a comparison clause (`years >= 5 ? 20 : 0` to
//! `years > 5 ? 20 : years === 5 ? 15 : 0`, #11442), because no single
//! `left == right` boundary describes it. When the changed line is the
//! owner's whole one-line `return`, the call's arguments are all literals,
//! and `literal_eval` evaluates both versions, the difference is known
//! exactly: `discount(5)` is `20` before and `15` after. A strict equality
//! matcher against `20` passes on the old version and fails on the new one;
//! an expected value that matches neither (`toBe(99)`) fails on both and
//! tells nothing apart, and two zeros of opposite sign never count. That is
//! the fact a mutant run would observe for this call, computed instead of
//! executed. The input must also sit at a comparison of the changed line:
//! one argument is exactly a literal operand compared with its parameter
//! (`5` against `years >= 5`), or both sides of a comparison evaluate to one
//! number there (`99` for `x + 1 >= 100`, #21469). An input away from every compared literal
//! (`price(150)` for `amount >= 100 ? 120 : amount` to
//! `amount > 100 ? 130 : amount`) separates the versions only through a
//! changed arm value, which tells nothing about the predicate.
//!
//! Everything here fails closed: an asynchronous or generator owner, any
//! statement before the return (on the declaration line too), a reassigned parameter, a non-literal or
//! non-scalar argument, an input off every compared literal, a wrapped or partial read of the result, a negated,
//! loose, partial or asymmetric matcher, a shadowed owner name, a promise
//! modifier, a fold of the `String` or `JSON` globals, a fold of `Math` where
//! the owner's or the test's file does more than read its members or another
//! file of the workspace may replace one, or any
//! expression the evaluator cannot read grants nothing.

use super::*;

/// Matchers that compare a primitive by `Object.is` semantics, so two
/// different primitives can never both equal one literal.
pub(super) fn strict_primitive_equality(assertion: &TypeScriptAssertion) -> bool {
    matches!(
        assertion.matcher.as_str(),
        "toBe" | "toEqual" | "toStrictEqual"
    ) || assertion.compares_reference_identity
}

/// A scalar literal, or a number with a minus sign (`-6`).
fn is_signed_scalar_literal(value: &str) -> bool {
    let number = value
        .strip_prefix('-')
        .filter(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
    is_scalar_literal(number.unwrap_or(value))
}

/// Whether no statement of the masked test body can leave or skip a part of
/// it, so an assertion written there runs: `if (!f(3)) return;` before the
/// assertion would keep it from running on both versions.
pub(super) fn runs_straight_through(code: &str) -> bool {
    !code
        .split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
        .any(|word| {
            matches!(
                word,
                "if" | "else"
                    | "return"
                    | "throw"
                    | "try"
                    | "switch"
                    | "while"
                    | "for"
                    | "do"
                    | "break"
                    | "continue"
            )
        })
}

/// What the classifier knows of a changed `return` beyond its own text.
#[derive(Clone, Copy)]
pub(crate) struct ChangedReturnScope {
    /// The changed condition names one boundary the boundary reader can
    /// follow (`x >= 100 && x <= 500`), and no test met it. Main never asked
    /// this module there, so every way in needs a test body that runs
    /// straight through.
    pub(crate) boundary_was_read: bool,
    /// Another file of the workspace may replace a member of `Math`
    /// ([`literal_eval::may_replace_math`]).
    pub(crate) math_patched_elsewhere: bool,
}

/// Assertions of an oracle-eligible related test that strictly compare
/// the whole result of an owner call whose literal arguments make the
/// changed one-line `return` evaluate to a different value before and after
/// the edit, with the expected literal equal to exactly one of the two, so
/// the assertion passes on one version and fails on the other. An unparsed
/// predicate may use any resolved import. A returned-value observation here
/// requires a call through an authenticated renamed default property.
///
/// The second value is the index in `candidates` of the first test holding
/// such an assertion.
#[allow(
    clippy::too_many_arguments,
    reason = "structurally distinct finding inputs; bundling them would allocate"
)]
fn separating_pins_and_first_observer(
    family: &ProbeFamily,
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
    single_line_replacement: bool,
    scope: ChangedReturnScope,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> (PinFacts, Option<usize>) {
    let mut facts = PinFacts::default();
    let mut first_observer = None;
    if !single_line_replacement
        || !matches!(
            owner.owner_kind,
            OwnerKind::Function | OwnerKind::ArrowFunction
        )
    {
        return (facts, first_observer);
    }
    let Some((old_expression, new_expression)) =
        plain_changed_return(line, line_text, old_line_text, owner, workspace_root)
    else {
        return (facts, first_observer);
    };
    if !changed_return_runs_unconditionally(line, owner, workspace_root)
        || !changed_return_is_first_statement(line, owner, workspace_root)
    {
        return (facts, first_observer);
    }
    // The evaluator folds `String`, `JSON` and `Math` as the built-in
    // globals and cannot see a module binding that rebinds one, so a grant
    // never rests on a fold of the first two, and on `Math` only when neither
    // file, nor another one of the workspace, could have changed it.
    let mentions = |name: &str| {
        [old_expression, new_expression].iter().any(|text| {
            text.split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
                .any(|token| token == name)
        })
    };
    if mentions("String") || mentions("JSON") {
        return (facts, first_observer);
    }
    let reads_math = mentions("Math");
    let math_is_untouched = |file: &Path| {
        workspace_root
            .and_then(|root| super::bounded_read::read_small_source(root, file))
            .is_some_and(|source| literal_eval::math_is_untouched(&source))
    };
    if reads_math && (scope.math_patched_elsewhere || !math_is_untouched(&owner.file)) {
        return (facts, first_observer);
    }
    let separates = |assertion: &TypeScriptAssertion| {
        matches!(assertion.oracle_kind, OracleKind::ExactValue)
            && assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
            && strict_primitive_equality(assertion)
            && assertion.mock_payload.is_none()
            && assertion.error_payload.is_none()
            && assertion
                .expected_value_or_variant
                .as_deref()
                .is_some_and(|expected| is_scalar_literal(expected.trim()))
    };
    // Every candidate is counted before filtering, so the index also names
    // the corresponding related-test row.
    for (index, candidate) in candidates
        .iter()
        .enumerate()
        .filter(|(_, candidate)| candidate.relation.uses_oracle())
    {
        let test = candidate.test;
        if local_identifier_declared_in_test_body(&test.body_text, &owner.name) {
            continue;
        }
        // The extracted assertion keeps no promise modifier, and a
        // synchronous value cannot satisfy `.resolves` or `.rejects`. Trivia
        // may sit between the dot and the modifier, so it is read without
        // whitespace.
        let code_words = ts_mask_literals_and_comments(&test.body_text);
        let code: String = code_words.chars().filter(|c| !c.is_whitespace()).collect();
        if code.contains(".resolves") || code.contains(".rejects") {
            continue;
        }
        if reads_math && !math_is_untouched(&test.file) {
            continue;
        }
        let straight = runs_straight_through(&code_words);
        let member_calls = renamed_default_member_calls(test, owner, alias_map, workspace_root);
        let mut aliases: Vec<_> = member_calls.iter().map(String::as_str).collect();
        let mut names = aliases.clone();
        let mut receivers = Vec::new();
        let mut bare_is_owner = false;
        if *family == ProbeFamily::Predicate {
            // The unparsed predicate witness also accepts its usual imports.
            receivers =
                unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root);
            bare_is_owner = test.imports_in_file.iter().any(|import| {
                !import.namespace
                    && import.local == owner.name
                    && import.imported.as_deref() == Some(owner.name.as_str())
                    && import_source_matches_owner(
                        import,
                        &test.file,
                        owner,
                        alias_map,
                        workspace_root,
                    )
            });
            aliases.extend(import_alias_owner_locals(
                test,
                owner,
                alias_map,
                workspace_root,
            ));
            names.extend(ts_owner_call_names(
                candidate,
                owner,
                alias_map,
                workspace_root,
            ));
        } else if names.is_empty() {
            continue;
        }
        for assertion in test.assertions.iter().filter(|a| separates(a)) {
            let Some(expected) = assertion.expected_value_or_variant.as_deref() else {
                continue;
            };
            let Some(arguments) =
                ts_observed_owner_call_arguments(test, assertion, &names, owner, &receivers)
            else {
                continue;
            };
            let expressions = [old_expression, new_expression];
            let at_boundary = (straight || !scope.boundary_was_read)
                && arguments
                    .iter()
                    .all(|argument| is_scalar_literal(argument.trim()))
                && argument_at_compared_literal(expressions, &owner.params, &arguments)
                || straight
                    && arguments
                        .iter()
                        .all(|argument| is_signed_scalar_literal(argument.trim()))
                    && literal_eval::a_comparison_is_on_its_boundary(
                        &owner.file,
                        expressions,
                        &owner.params,
                        &arguments,
                    );
            if !at_boundary
                || !observes_imported_owner_result(
                    test,
                    assertion,
                    owner,
                    &receivers,
                    bare_is_owner,
                    &aliases,
                )
            {
                continue;
            }
            if literal_eval::expected_literal_splits_versions(
                &owner.file,
                old_expression,
                new_expression,
                &owner.params,
                &arguments,
                expected.trim(),
            ) == Some(true)
            {
                facts.credit(&test.file, assertion);
                first_observer.get_or_insert(index);
                if *family == ProbeFamily::Predicate {
                    // The predicate decision only needs one boundary witness.
                    return (facts, first_observer);
                }
            }
        }
    }
    (facts, first_observer)
}

/// The pins of [`separating_pins_and_first_observer`].
#[allow(
    clippy::too_many_arguments,
    reason = "structurally distinct finding inputs; bundling them would allocate"
)]
pub(crate) fn ts_changed_return_separating_pins(
    family: &ProbeFamily,
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
    single_line_replacement: bool,
    scope: ChangedReturnScope,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> PinFacts {
    separating_pins_and_first_observer(
        family,
        line,
        line_text,
        old_line_text,
        single_line_replacement,
        scope,
        owner,
        candidates,
        alias_map,
        workspace_root,
    )
    .0
}

/// Index of the first test whose exact assertion distinguishes the two
/// one-line returns when a predicate has no single readable boundary.
/// The asserted call must supply literal inputs, and the expected value
/// must equal exactly one result. `Some` exactly when
/// [`ts_changed_return_separating_pins`] credits a pin for the predicate
/// family, so the witness decision and the named observer cannot disagree.
#[allow(
    clippy::too_many_arguments,
    reason = "structurally distinct finding inputs; bundling them would allocate"
)]
pub(crate) fn ts_changed_return_observer_index(
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
    single_line_replacement: bool,
    scope: ChangedReturnScope,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<usize> {
    separating_pins_and_first_observer(
        &ProbeFamily::Predicate,
        line,
        line_text,
        old_line_text,
        single_line_replacement,
        scope,
        owner,
        candidates,
        alias_map,
        workspace_root,
    )
    .1
    .or_else(|| {
        old_line_text.and_then(|old| {
            ts_dropped_disjunct_argument_state_observer_index(
                line,
                line_text,
                old,
                single_line_replacement,
                owner,
                candidates,
                alias_map,
                workspace_root,
            )
        })
    })
}

/// Whether the changed `return` is the owner's first statement: only
/// whitespace and comments sit between the owner's opening brace and the
/// changed line, so no earlier statement can throw, rebind a parameter or
/// change what the return reads. A `{` in the signature (a default `{}` or an
/// object type) leaves code after the first brace and refuses.
pub(super) fn changed_return_is_first_statement(
    line: usize,
    owner: &TypeScriptOwner,
    workspace_root: Option<&Path>,
) -> bool {
    let Some(lines) = owner_source_lines(owner, workspace_root) else {
        return false;
    };
    if one_line_owner_only_returns(line, owner, &lines) {
        return true;
    }
    let Some(changed) = line.checked_sub(owner.start_line) else {
        return false;
    };
    let head = lines
        .iter()
        .take(changed)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join("\n");
    ts_mask_literals_and_comments(&head)
        .split_once('{')
        .is_some_and(|(_, prefix)| prefix.trim().is_empty())
}

/// Whether a comparison in one of `expressions` has a parameter on one side
/// and, on the other, exactly the literal passed for that parameter. Only the
/// operators `===`, `!==`, `==`, `!=`, `>=`, `<=`, `>` and `<` count; an
/// operand is the text between the operator and the nearest delimiter, so a
/// compound operand such as `years + 1` never matches.
fn argument_at_compared_literal(
    expressions: [&str; 2],
    params: &[String],
    arguments: &[String],
) -> bool {
    const OPERATORS: [&str; 8] = ["===", "!==", "==", "!=", ">=", "<=", ">", "<"];
    const DELIMITERS: &[char] = &['(', ')', '?', ':', ',', '&', '|', ';', '=', '<', '>', '!'];
    let pairs: Vec<(&str, &str)> = params
        .iter()
        .zip(arguments)
        .map(|(param, argument)| (param.trim(), argument.trim()))
        .collect();
    expressions.iter().any(|expression| {
        // A comparison inside a comment compares nothing. Masking also blanks
        // string contents, so a compared string literal never matches.
        let masked = ts_mask_literals_and_comments(expression);
        let expression = masked.as_str();
        let mut index = 0;
        while index < expression.len() {
            let Some(operator) = OPERATORS
                .iter()
                .find(|operator| expression[index..].starts_with(**operator))
            else {
                index += expression[index..].chars().next().map_or(1, char::len_utf8);
                continue;
            };
            let before = &expression[..index];
            let after = &expression[index + operator.len()..];
            index += operator.len();
            // `=>`, `>>`, `<<` and a generic `<T>` are not comparisons.
            let previous = before.chars().next_back();
            if matches!(previous, Some('=' | '<' | '>'))
                || matches!(after.chars().next(), Some('<' | '>'))
            {
                continue;
            }
            let left = before.rsplit(DELIMITERS).next().unwrap_or_default().trim();
            let right = after.split(DELIMITERS).next().unwrap_or_default().trim();
            if pairs.iter().any(|(param, argument)| {
                (left == *param && right == *argument) || (left == *argument && right == *param)
            }) {
                return true;
            }
        }
        false
    })
}

/// RIPR-SPEC-0027 (#18984). An unchanged inline guard can still guard a
/// changed literal return. Require the same direct `if` in the owner body,
/// with only the array replaced and a different length on the two sides.
fn inline_array_change(
    owner: &TypeScriptOwner,
    line: usize,
    current: &str,
    old: &str,
) -> Option<(String, String)> {
    let source = owner.source_text.as_deref()?;
    let offset = line.checked_sub(owner.source_start_line())?;
    if !current.contains('[') || source.lines().nth(offset)?.trim() != current.trim() {
        return None;
    }
    let old = old.trim().to_owned();
    parse_on_worker(&owner.file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if !parsed.errors.is_empty() || parsed.panicked {
            return None;
        }
        let function = match parsed.program.body.as_slice() {
            [Statement::FunctionDeclaration(function)] => function,
            [Statement::ExportNamedDeclaration(export)] => {
                let Declaration::FunctionDeclaration(function) = export.declaration.as_ref()?
                else {
                    return None;
                };
                function
            }
            _ => return None,
        };
        if function.r#async || function.generator {
            return None;
        }
        let source_line = source.lines().nth(offset)?.trim();
        let statement = function.body.as_ref()?.statements.iter().find(|stmt| {
            stmt.span().source_text(source) == source_line
                && source[..stmt.span().start as usize].matches('\n').count() == offset
        })?;
        let Statement::IfStatement(branch) = statement else {
            return None;
        };
        let Statement::ReturnStatement(ret) = &branch.consequent else {
            return None;
        };
        let Expression::ArrayExpression(array) = ret.argument.as_ref()? else {
            return None;
        };
        if branch.alternate.is_some() || !literal_array_elements(array) {
            return None;
        }
        let prefix = source.get(branch.span.start as usize..array.span.start as usize)?;
        let previous = old.strip_prefix(prefix)?.trim_end_matches(';').trim_end();
        let Expression::ArrayExpression(base) =
            Parser::new(allocator, previous, source_type_for(file))
                .parse_expression()
                .ok()?
        else {
            return None;
        };
        if base.span.source_text(previous) != previous
            || !literal_array_elements(&base)
            || base.elements.len() == array.elements.len()
        {
            return None;
        }
        // A pin for [] cannot distinguish two arms that both return [].
        // Refuse even a possible tie on the length of another literal.
        struct OtherArray(usize, bool);
        impl<'a> oxc_ast_visit::Visit<'a> for OtherArray {
            fn visit_return_statement(&mut self, statement: &oxc_ast::ast::ReturnStatement<'a>) {
                if let Some(value) = &statement.argument
                    && let Expression::ArrayExpression(array) = value.get_inner_expression()
                    && array.elements.len() == self.0
                {
                    self.1 = true;
                }
            }
        }
        let mut other = OtherArray(base.elements.len(), false);
        oxc_ast_visit::Visit::visit_function_body(&mut other, function.body.as_ref()?);
        (!other.1).then(|| {
            (
                branch.test.span().source_text(source).to_owned(),
                previous.to_owned(),
            )
        })
    })
    .ok()
    .flatten()
}

/// Require a whole-result deep equality against the old array. Another
/// returned value or an input known to skip the arm cannot supply this pin.
pub(super) fn inline_array_return_witnessed(
    owner: &TypeScriptOwner,
    line: usize,
    current: &str,
    old: &str,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    use super::guard_entry_guard::{
        CallInputs, GuardCondition, call_excludes_arm, parameter_defaults,
    };
    let Some((condition, previous)) = inline_array_change(owner, line, current, old) else {
        return false;
    };
    let Some(source) = owner.source_text.as_deref() else {
        return false;
    };
    let Some(defaults) = parameter_defaults(source, &owner.params) else {
        return false;
    };
    let guard = GuardCondition::inline(condition);
    candidates.iter().any(|candidate| {
        let test = candidate.test;
        if !candidate.relation.uses_oracle()
            || local_identifier_declared_in_test_body(&test.body_text, &owner.name)
            || !test.imports_in_file.iter().any(|import| {
                !import.namespace
                    && import.local == owner.name
                    && import.imported.as_deref() == Some(owner.name.as_str())
                    && import_source_matches_owner(
                        import,
                        &test.file,
                        owner,
                        alias_map,
                        workspace_root,
                    )
            })
        {
            return false;
        }
        let code_words = ts_mask_literals_and_comments(&test.body_text);
        let code: String = code_words.chars().filter(|c| !c.is_whitespace()).collect();
        if code.contains(".resolves") || code.contains(".rejects") {
            return false;
        }
        test.assertions.iter().any(|assertion| {
            if !matches!(assertion.matcher.as_str(), "toEqual" | "toStrictEqual")
                || assertion.oracle_kind != OracleKind::ExactValue
                || assertion.oracle_strength != OracleStrength::Strong
                || assertion.expected_value_or_variant.as_deref() != Some(previous.as_str())
            {
                return false;
            }
            let Some(arguments) =
                ts_observed_owner_call_arguments(test, assertion, &[&owner.name], owner, &[])
            else {
                return false;
            };
            let inputs = CallInputs {
                owner_source: source,
                params: &owner.params,
                defaults: &defaults,
                options: &[],
                arguments: &arguments,
                test_file: &test.file,
            };
            arguments.len() == owner.params.len()
                && arguments.iter().all(|arg| is_scalar_literal(arg.trim()))
                && !call_excludes_arm(&inputs, std::slice::from_ref(&guard))
        })
    })
}
/// #6594. A strict equality expecting neither result of a changed offset
/// fails on both versions, even though its input exercises the change.
/// Require the same proof for every strong assertion. An unreadable pin
/// might distinguish the edit and must keep the existing verdict.
pub(crate) fn ts_unmatched_offset_pin(
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<String> {
    let [param] = owner.params.as_slice() else {
        return None;
    };
    let root = workspace_root?;
    let old = returned_line_expression(old_line_text?)?;
    let new = returned_line_expression(line_text)?;
    let offset = |expr: &str| {
        let rest = expr.strip_prefix(param.as_str())?.trim_start();
        if let Some(value) = rest.strip_prefix('+') {
            unsigned_integer(value)
        } else {
            Some(-unsigned_integer(rest.strip_prefix('-')?)?)
        }
    };
    let (before, after) = (offset(old)?, offset(new)?);
    if before == after {
        return None;
    }
    direct_comparison::sole_return(root, owner, line, line_text)?;
    let mut sample = None;
    for candidate in candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        let test = candidate.test;
        let name = owner.name.as_str();
        if !test.mocks_in_file.is_empty()
            || test
                .type_only_import_locals
                .iter()
                .any(|local| local == name)
            || local_identifier_declared_in_test_body(&test.body_text, name)
            || !test.imports_in_file.iter().any(|import| {
                !import.namespace
                    && import.local == name
                    && import.imported.as_deref() == Some(name)
                    && direct_comparison::exact_owner_file(
                        root,
                        &test.file,
                        &import.source,
                        &owner.file,
                    )
                    && import_source_matches_owner(
                        import,
                        &test.file,
                        owner,
                        alias_map,
                        workspace_root,
                    )
            })
        {
            return None;
        }
        let code: String = ts_mask_literals_and_comments(&test.body_text)
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        if code.contains(".resolves") || code.contains(".rejects") {
            return None;
        }
        for assertion in &test.assertions {
            if assertion.oracle_strength.rank() < OracleStrength::Strong.rank() {
                continue;
            }
            if !matches!(assertion.oracle_kind, OracleKind::ExactValue)
                || !matches!(
                    assertion.matcher.as_str(),
                    "toBe" | "toEqual" | "toStrictEqual"
                )
                || assertion.argument_count != 1
            {
                return None;
            }
            let actual = assertion.observed_expression.as_deref()?.trim();
            let input = unsigned_integer(
                actual
                    .strip_prefix(name)?
                    .trim_start()
                    .strip_prefix('(')?
                    .strip_suffix(')')?,
            )?;
            let expected = unsigned_integer(assertion.expected_value_or_variant.as_deref()?)?;
            let old = input + before;
            let new = input + after;
            if expected == old || expected == new {
                return None;
            }
            sample.get_or_insert_with(|| format!(
                "The assertion on `{name}({input})` expects `{expected}` and fails on both versions. The return value changed from `{old}` to `{new}`. Check which result the test should expect."
            ));
        }
    }
    sample
}

// A u32 plus or minus a u32 is exact in both i64 and a JavaScript Number.
// Leading zeros may use legacy octal semantics, so refuse them.
fn unsigned_integer(text: &str) -> Option<i64> {
    boundary_input::integer_literal(text).filter(|value| u32::try_from(*value).is_ok())
}

/// #20455: a dropped `|| !param` on an early-return `if` where the killing
/// test calls the owner with `param` at `false` (explicitly or by default)
/// and asserts `Object.isFrozen` on a nested property of another argument.
pub(crate) fn ts_dropped_disjunct_argument_state_observer_index(
    line: usize,
    line_text: &str,
    old_line_text: &str,
    single_line_replacement: bool,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<usize> {
    let dropped = ts_dropped_boolean_operand(old_line_text, line_text)?;
    if dropped.operator != "||" {
        return None;
    }
    let param = dropped
        .operand
        .strip_prefix('!')
        .filter(|name| owner.params.iter().any(|param| param == *name))?;
    if !single_line_replacement
        || !matches!(
            owner.owner_kind,
            OwnerKind::Function | OwnerKind::ArrowFunction
        )
        || typescript_if_condition(old_line_text).is_none()
        || typescript_if_condition(line_text).is_none()
        || !changed_return_is_first_statement(line, owner, workspace_root)
        || !changed_return_runs_unconditionally(line, owner, workspace_root)
    {
        return None;
    }
    let param_index = owner.params.iter().position(|name| name == param)?;
    let default_false = owner_param_defaults_false(owner, param, workspace_root);
    for (index, candidate) in candidates.iter().enumerate() {
        let test = candidate.test;
        if !candidate.relation.uses_oracle()
            || local_identifier_declared_in_test_body(&test.body_text, &owner.name)
            || !test_imports_unrenamed_owner(test, owner, alias_map, workspace_root)
        {
            continue;
        }
        if test.assertions.iter().any(|assertion| {
            assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
                && matches!(assertion.oracle_kind, OracleKind::ExactValue)
                && strict_primitive_equality(assertion)
                && assertion
                    .expected_value_or_variant
                    .as_deref()
                    .is_some_and(|expected| expected.trim() == "false")
                && object_is_frozen_member(assertion.observed_expression.as_deref()).is_some_and(
                    |(root, _)| {
                        !root_bound_with_object_freeze_initializer(&test.body_text, root)
                            && test_calls_owner_with_param_false(
                                &test.body_text,
                                &owner.name,
                                param_index,
                                default_false,
                                root,
                                assertion.line,
                                assertion.observed_start,
                            )
                    },
                )
        }) {
            return Some(index);
        }
    }
    None
}

fn test_imports_unrenamed_owner(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    test.imports_in_file.iter().any(|import| {
        !import.namespace
            && import.local == owner.name
            && import.imported.as_deref() == Some(owner.name.as_str())
            && import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
    })
}

fn root_bound_with_object_freeze_initializer(body: &str, root: &str) -> bool {
    if !body.contains(root) {
        return false;
    }
    let masked = ts_mask_literals_and_comments(body);
    let compact: String = masked.chars().filter(|ch| !ch.is_whitespace()).collect();
    compact.contains(&format!("const{root}=Object.freeze("))
        || compact.contains(&format!("let{root}=Object.freeze("))
}

fn owner_signature_source(
    owner: &TypeScriptOwner,
    workspace_root: Option<&Path>,
) -> Option<String> {
    owner.source_text.clone().or_else(|| {
        super::classifier::owner_source_lines(owner, workspace_root)?
            .into_iter()
            .next()
    })
}

fn owner_parameter_parts(owner_source: &str, params: &[String]) -> Option<Vec<String>> {
    let masked = ts_mask_literals_and_comments(owner_source);
    let open = masked.find('(')?;
    let mut depth = 0usize;
    let mut end = None;
    for (at, c) in masked[open..].char_indices() {
        match c {
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(open + at);
                    break;
                }
            }
            _ => {}
        }
    }
    let end = end?;
    let list = &masked[open + 1..end];
    let (mut depth, mut start) = (0usize, 0usize);
    let mut parts = Vec::new();
    for (at, c) in list.char_indices() {
        match c {
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(list[start..at].trim().to_string());
                start = at + 1;
            }
            _ => {}
        }
    }
    if !list[start..].trim().is_empty() {
        parts.push(list[start..].trim().to_string());
    }
    (parts.len() == params.len()).then_some(parts)
}

fn parameter_part_default_is_false(part: &str) -> bool {
    part.match_indices('=')
        .find(|(at, _)| {
            let after = &part[*at + 1..];
            !after.starts_with(['>', '=']) && !part[..*at].ends_with(['=', '!'])
        })
        .is_some_and(|(at, _)| part[at + 1..].trim() == "false")
}

fn owner_param_defaults_false(
    owner: &TypeScriptOwner,
    param: &str,
    workspace_root: Option<&Path>,
) -> bool {
    let Some(source) = owner_signature_source(owner, workspace_root) else {
        return false;
    };
    let Some(parts) = owner_parameter_parts(&source, &owner.params) else {
        return false;
    };
    let Some(index) = owner.params.iter().position(|name| name == param) else {
        return false;
    };
    let Some(part) = parts.get(index) else {
        return false;
    };
    let ident: String = part
        .chars()
        .take_while(|ch| crate::analysis::is_name_letter(*ch) || matches!(ch, '_' | '$'))
        .collect();
    ident == param && parameter_part_default_is_false(part)
}

fn object_is_frozen_member(observed: Option<&str>) -> Option<(&str, &str)> {
    let observed = observed?.trim();
    let inner = observed
        .strip_prefix("Object.isFrozen(")?
        .trim()
        .strip_suffix(')')?
        .trim();
    let (root, field) = inner.split_once('.')?;
    let root = root.trim();
    let field = field.trim().trim_matches(['"', '\'']);
    (!root.is_empty() && !field.is_empty()).then_some((root, field))
}

fn owner_bare_call_opens_at(body: &str, at: usize, owner: &str) -> bool {
    use oxc_syntax::identifier::is_identifier_part;
    let Some(suffix) = body.get(at..) else {
        return false;
    };
    if !suffix.starts_with(owner) {
        return false;
    }
    if !suffix[owner.len()..].trim_start().starts_with('(') {
        return false;
    }
    let before = body.get(..at).unwrap_or_default();
    if before.chars().next_back().is_some_and(is_identifier_part) {
        return false;
    }
    !before.trim_end().ends_with('.')
}

fn assertion_root_reaches_call(
    body: &str,
    at: usize,
    arguments: &[String],
    argument_root: &str,
) -> bool {
    if arguments
        .iter()
        .any(|argument| argument.trim() == argument_root)
    {
        return true;
    }
    let before = body.get(..at).unwrap_or_default().trim_end();
    before.ends_with(&format!("const {argument_root} ="))
        || before.ends_with(&format!("let {argument_root} ="))
        || before.ends_with(&format!("{argument_root} ="))
}

fn source_line_at(body: &str, byte_offset: usize) -> usize {
    body.get(..byte_offset)
        .map(|prefix| prefix.bytes().filter(|byte| *byte == b'\n').count() + 1)
        .unwrap_or(1)
}

fn test_calls_owner_with_param_false(
    body: &str,
    owner: &str,
    param_index: usize,
    default_false: bool,
    argument_root: &str,
    assertion_line: usize,
    assertion_observed_start: Option<u32>,
) -> bool {
    let callback = super::classifier::test_callback_block(body).unwrap_or(body);
    let callback_start = body
        .find(callback)
        .filter(|start| callback_start_matches(body, *start, callback))
        .unwrap_or(0);
    let masked = ts_mask_literals_and_comments(callback);
    let needle = format!("{owner}(");
    for (at, _) in masked.match_indices(&needle) {
        let at = callback_start + at;
        if assertion_observed_start.is_some_and(|start| at >= start as usize) {
            continue;
        }
        let call_line = source_line_at(body, at);
        if assertion_observed_start.is_none() && call_line >= assertion_line {
            continue;
        }
        if !owner_bare_call_opens_at(body, at, owner) {
            continue;
        }
        let rest = body[at + owner.len()..].trim_start();
        let Some(arguments) = super::classifier::balanced_call_arguments(&rest[1..]) else {
            continue;
        };
        let arguments = super::classifier::positional_prefix(arguments);
        let param_false = match arguments.get(param_index) {
            None => default_false,
            Some(argument) => argument.trim() == "false",
        };
        if param_false && assertion_root_reaches_call(body, at, &arguments, argument_root) {
            return true;
        }
    }
    false
}

fn callback_start_matches(body: &str, start: usize, callback: &str) -> bool {
    body.get(start..start + callback.len()) == Some(callback)
}
