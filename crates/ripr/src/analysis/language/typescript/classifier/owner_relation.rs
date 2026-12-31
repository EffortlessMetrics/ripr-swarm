//! RIPR-SPEC-0248 rule 3: assertions that only compare results of the changed
//! function with each other.
//!
//! ```ts
//! const a = normalize(text);
//! const b = normalize(text);
//! expect(a).toBe(b);
//! ```
//!
//! Both sides move together, and a constant return value satisfies the
//! relation, so it cannot notice a changed return value.

use super::*;

/// Whether at least one value assertion compares the whole result of an owner
/// call with that of another one (`normalize(normalize(text))` against
/// `normalize(text)`), and every owner call of the related tests sits in such
/// an assertion. Either side may be a local that holds the result (#23051).
/// Two calls that agree on the new version alone keep the credit too (#23124).
/// Any other assertion on the owner (a weak matcher included), an owner call
/// outside the assertions and any further use of such a local keeps the credit.
pub(super) fn assertions_only_relate_owner_calls(context: &TsPostLadderContext<'_>) -> bool {
    let owner = context.owner;
    let mut relational = false;
    for candidate in context.candidates {
        let body = &candidate.test.body_text;
        if !matches!(
            candidate.relation,
            TypeScriptRelationKind::DirectOwnerCall
                | TypeScriptRelationKind::ImportAliasOwnerCall
                | TypeScriptRelationKind::ImportedOwnerCall
        ) || local_identifier_declared_in_test_body(body, &owner.name)
        {
            return false;
        }
        let names =
            ts_owner_call_names(candidate, owner, context.alias_map, context.workspace_root);
        let receivers = unshadowed_owner_namespace_receivers(
            candidate.test,
            owner,
            context.alias_map,
            context.workspace_root,
        );
        let is_owner_call =
            |text: &str| ts_whole_owner_call_arguments(text, &names, owner, &receivers).is_some();
        let results = held_results(body, is_owner_call);
        let mut uses = vec![0; results.len()];
        let mut accounted = 0;
        for assertion in &candidate.test.assertions {
            let observed = assertion.observed_expression.as_deref().unwrap_or_default();
            let expected = assertion.dynamic_expected_text.as_deref();
            let holds = |text: &str| results.iter().any(|(local, _)| *local == text.trim());
            if !ts_assertion_mentions_owner(assertion, &names, &receivers) && !holds(observed) {
                continue;
            }
            let Some(expected) = expected else {
                return false;
            };
            let observes_result = holds(observed)
                || ts_observed_owner_call_arguments(
                    candidate.test,
                    assertion,
                    &names,
                    owner,
                    &receivers,
                )
                .is_some();
            if !(ts_is_value_assertion(assertion)
                && observes_result
                && (is_owner_call(expected) || holds(expected)))
                || assertion.compares_reference_identity && remembers_results(context)
            {
                return false;
            }
            // `expect(f("A")).toBe(f("a"))` notices a dropped `toLowerCase()`.
            let call_of = |text: &str| {
                let held = results.iter().find(|(local, _)| *local == text.trim());
                let call = held.map_or(text, |(_, call)| *call);
                // The reader below leaves out what a spread hands over.
                if call.contains("...") {
                    return None;
                }
                ts_whole_owner_call_arguments(call, &names, owner, &receivers)
            };
            if context.single_line_replacement
                && let Some(one) = call_of(observed)
                && let Some(other) = call_of(expected)
                && one != other
                && unseen_change::ts_calls_agree_on_new_alone(
                    &unseen_change::ReplacedLine {
                        number: context.line,
                        text: context.line_text,
                        old_text: context.old_line_text,
                    },
                    owner,
                    (&one, &other),
                    context.workspace_root,
                )
            {
                return false;
            }
            for side in [observed, expected] {
                accounted += ts_owner_calls_in(side, &names, &receivers);
                for ((local, _), used) in results.iter().zip(&mut uses) {
                    *used += mentions_of(side, local);
                }
            }
            relational = true;
        }
        for ((local, call), used) in results.iter().zip(uses) {
            if used == 0 {
                continue;
            }
            // Its declaration is the one mention outside the assertions.
            if mentions_of(body, local) != used + 1 {
                return false;
            }
            accounted += ts_owner_calls_in(call, &names, &receivers);
        }
        if ts_owner_calls_in(body, &names, &receivers) != accounted
            || ts_owner_mentions_in(&ts_mask_literals_and_comments(body), &names) != accounted
        {
            return false;
        }
    }
    relational
}

fn mentions_of(text: &str, local: &str) -> usize {
    ts_owner_mentions_in(&ts_mask_literals_and_comments(text), &[local])
}

/// The locals of `body` that a single-line `const local = <whole owner call>;`
/// or `let` binds, each with its call. One declared twice counts neither time:
/// the second declaration is a mention no assertion accounts for.
fn held_results(body: &str, is_owner_call: impl Fn(&str) -> bool) -> Vec<(&str, &str)> {
    let mut results: Vec<(&str, &str)> = Vec::new();
    for line in body.lines().map(str::trim) {
        let Some(rest) = ["const ", "let "]
            .iter()
            .find_map(|word| line.strip_prefix(word))
        else {
            continue;
        };
        let Some((local, call)) = rest.split_once('=') else {
            continue;
        };
        let local = local.trim();
        let call = call.trim();
        let call = call.strip_suffix(';').unwrap_or(call).trim();
        if is_plain_identifier(local)
            && !results.iter().any(|(known, _)| *known == local)
            && is_owner_call(call)
        {
            results.push((local, call));
        }
    }
    results
}

/// Whether the owner may hand out a result it kept, so that `toBe` between two
/// of them checks more than the value: a cache, or a name outside the function
/// that it writes (`client = new Client()`). The edit may be what takes the
/// cache away, so the replaced line is asked too.
fn remembers_results(context: &TsPostLadderContext<'_>) -> bool {
    let owner = context.owner;
    let Some(lines) = owner_source_lines(owner, context.workspace_root) else {
        return false;
    };
    let code = ts_mask_literals_and_comments(&lines.join("\n"));
    let old_line = context.old_line_text.unwrap_or_default();
    let old_line = ts_mask_literals_and_comments(old_line);
    let line = ts_mask_literals_and_comments(context.line_text);
    [&code, &old_line]
        .into_iter()
        .any(|version| keeps_a_value(version, &code, owner))
        || hands_out_one_object(&line, &old_line, &code, owner)
        || hands_out_one_object(&old_line, &line, &code, owner)
}

/// Whether `kept` hands out a name of the file (`s.items ?? EMPTY`, or
/// `store.state`) where `fresh`, the other version of the line, makes an object
/// on each call (`s.items ?? new Array()`).
fn hands_out_one_object(kept: &str, fresh: &str, code: &str, owner: &TypeScriptOwner) -> bool {
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$';
    let mentions =
        |text: &str, name: &str| text.split(|ch: char| !is_word(ch)).any(|word| word == name);
    let own = |name: &str| {
        owner.params.iter().any(|param| param == name)
            || code.lines().enumerate().any(|(index, line)| {
                // The signature, or a declaration up to its value.
                let head = if index == 0 {
                    let signature = line.split("return ").next().unwrap_or(line);
                    signature
                        .rsplit_once("=>")
                        .map_or(signature, |(head, _)| head)
                } else {
                    line.split(" = ").next().unwrap_or(line)
                };
                let declares = index == 0
                    || ["const", "let", "var", "function"]
                        .iter()
                        .any(|word| mentions(head, word));
                declares && mentions(head, name)
            })
    };
    let makes_one = returned_operands(fresh).iter().any(|operand| {
        operand.contains(['(', '{', '['])
            || operand.starts_with("new ")
            || operand.starts_with("function")
    });
    makes_one
        && returned_operands(kept).iter().any(|operand| {
            let root = operand.split('.').next().unwrap_or(operand);
            operand.split('.').all(is_plain_identifier)
                && !matches!(
                    root,
                    "undefined" | "null" | "true" | "false" | "NaN" | "Infinity" | "this"
                )
                && !own(root)
        })
}

/// The values a returned expression chooses from: `a ?? b` gives `a` and `b`.
fn returned_operands(line: &str) -> Vec<&str> {
    let line = line.trim();
    let value = match line.split_once("return ") {
        Some((_, value)) => value,
        None => line.split_once("=> ").map_or("", |(_, value)| value),
    };
    let value = value.trim_end_matches(['}', ' ', ';']);
    value
        .split("??")
        .flat_map(|part| part.split("||"))
        .flat_map(|part| part.split("&&"))
        .flat_map(|part| part.split(" ? "))
        .flat_map(|part| part.split(" : "))
        .map(|operand| operand.trim())
        .map(|operand| {
            operand
                .strip_prefix('(')
                .and_then(|inner| inner.strip_suffix(')'))
                .unwrap_or(operand)
        })
        .collect()
}

/// Whether `version`, the function `code` or one replaced line of it, reads a
/// cache or writes a name that the function does not declare.
fn keeps_a_value(version: &str, code: &str, owner: &TypeScriptOwner) -> bool {
    let lower = version.to_ascii_lowercase();
    if ["cache", "memo", "??=", "||=", ".get(", ".has("]
        .iter()
        .any(|word| lower.contains(word))
    {
        return true;
    }
    version.match_indices('=').any(|(at, _)| {
        if version[at + 1..].starts_with(['=', '>']) {
            return false;
        }
        // `total += n` writes `total` too.
        let before = version[..at].trim_end_matches(['+', '-', '*', '/', '%']);
        let before = before.trim_end();
        let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$';
        let name = before.rsplit(|ch: char| !is_word(ch)).next().unwrap_or("");
        let head = before[..before.len() - name.len()].trim_end();
        is_plain_identifier(name)
            && !head.ends_with(['.', ':', ','])
            && !["const", "let", "var"]
                .iter()
                .any(|word| head.ends_with(word))
            && !owner.params.iter().any(|param| param == name)
            && !["const ", "let ", "var "].iter().any(|word| {
                let declared = format!("{word}{name}");
                code.contains(&declared) || version.contains(&declared)
            })
    })
}
