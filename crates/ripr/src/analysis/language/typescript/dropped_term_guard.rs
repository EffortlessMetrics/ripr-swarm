//! RIPR-SPEC-0248 rule 1: a change that only drops (or adds) one additive
//! term needs a tested input where that term is not zero.
//!
//! `return { tier, totalCents: total + shippingFee(subtotalCents) }` becoming
//! `return { tier, totalCents: total }` changes the result only when the
//! dropped term is non-zero. An exact assertion on `quote(6000, 100)` passes
//! on both versions when `shippingFee(6000)` is `0`, however exact the
//! matcher is. So an `exposed` ladder result whose change is one additive
//! term keeps its credit only when the term folds to a non-zero number for
//! the arguments of an observed owner call; otherwise it reads
//! `weakly_exposed`.

use super::*;

/// The additive term one side of the change carries and the other lacks:
/// `a + t` against `a`, `a - t` against `a`, or `t + a` against `a`, in either
/// direction. The term is returned as written. Anything else (a replaced
/// operand, an operator that binds tighter than `+`, a compound assignment,
/// an unbalanced or statement-level fragment) is `None`, and so is a term
/// that names nothing: a literal term is the same for every input, so a
/// non-zero one always changes the value and a zero one is an equivalent
/// edit this rule does not judge.
pub(crate) fn ts_dropped_additive_term(old_line: &str, new_line: &str) -> Option<String> {
    let (old, new) = (old_line.trim(), new_line.trim());
    let (long, short) = if old.chars().count() > new.chars().count() {
        (old, new)
    } else {
        (new, old)
    };
    let long_chars: Vec<char> = long.chars().collect();
    let short_chars: Vec<char> = short.chars().collect();
    let prefix = long_chars
        .iter()
        .zip(&short_chars)
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = long_chars[prefix..]
        .iter()
        .rev()
        .zip(short_chars[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    if prefix + suffix != short_chars.len() {
        return None; // the short side is not the long side minus one span
    }
    let before: String = long_chars[..prefix].iter().collect();
    let removed: String = long_chars[prefix..long_chars.len() - suffix]
        .iter()
        .collect();
    let after: String = long_chars[long_chars.len() - suffix..].iter().collect();
    trailing_term(&before, &removed, &after)
        .or_else(|| leading_term(&before, &removed, &after))
        .filter(|term| names_something(term))
}

/// RIPR-SPEC-0248 rule 1, string amendment (#17784): `true` when `term` is
/// one owner parameter the body never rebinds and the observed call passes
/// it a plain string literal that no arithmetic reads as a number.
///
/// `ch + str + ch` against `ch + str` with `wrap('a', '*')`: `+` appends
/// `'*'`, so the two versions differ for that call, and `-` would turn the
/// result into `NaN`. A string that is empty or blank appends nothing a
/// trimmed comparison sees and subtracts as `0`; one that holds a digit, or
/// spells `Infinity`, can subtract as a number (`total - '0'`). Those, a
/// template with an interpolation, an escape, and any argument that is not
/// a literal stay with the numeric fold.
pub(crate) fn ts_string_argument_witnesses_term(
    term: &str,
    params: &[String],
    stable: &[bool],
    arguments: &[String],
) -> bool {
    let term = term.trim();
    params
        .iter()
        .position(|name| name == term)
        .filter(|&index| stable.get(index).copied().unwrap_or(false))
        .and_then(|index| arguments.get(index))
        .and_then(|argument| non_numeric_string_literal(argument))
        .is_some()
}

/// The content of a plain string literal (no escape, no inner quote, no
/// template interpolation) that is not blank and that `Number(...)` reads
/// as `NaN`: it holds no digit and is not a spelling of `Infinity`.
fn non_numeric_string_literal(argument: &str) -> Option<&str> {
    let argument = argument.trim();
    let quote = argument
        .chars()
        .next()
        .filter(|c| matches!(c, '"' | '\'' | '`'))?;
    let inner = argument.strip_prefix(quote)?.strip_suffix(quote)?;
    let plain = !inner.contains(['"', '\'', '`', '\\']) && !inner.contains("${");
    let content = inner.trim();
    let numeric = content.chars().any(|c| c.is_ascii_digit())
        || content.trim_start_matches(['+', '-']) == "Infinity";
    (plain && !content.is_empty() && !numeric).then_some(inner)
}

/// `true` when `term` has an identifier outside its literals; the `x` of
/// `0x10` or the `e` of `1e3` continues a number and names nothing.
fn names_something(term: &str) -> bool {
    let masked = ts_mask_literals_and_comments(term);
    let mut previous = ' ';
    masked.chars().any(|c| {
        let starts = (c.is_alphabetic() || c == '_' || c == '$')
            && !(crate::analysis::is_name_letter(previous) || previous == '_' || previous == '$');
        previous = c;
        starts
    })
}

/// `true` when `term` has a `+` or `-` outside brackets past its first
/// character: `- b + c` drops `-b + c`, not `-(b + c)`.
fn has_top_level_additive(term: &str) -> bool {
    let masked = ts_mask_literals_and_comments(term.trim());
    let mut depth = 0usize;
    masked.char_indices().any(|(index, c)| {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        index > 0 && depth == 0 && matches!(c, '+' | '-')
    })
}

/// `left + term` / `left - term` with ` + term` removed.
fn trailing_term(before: &str, removed: &str, after: &str) -> Option<String> {
    let rest = removed.trim_start();
    let operator = rest.chars().next().filter(|c| matches!(c, '+' | '-'))?;
    let term = &rest[operator.len_utf8()..];
    if term.starts_with(['+', '-', '='])
        || (operator == '-' && has_top_level_additive(term))
        || !ends_operand(before)
        || !closes_term(after)
    {
        return None;
    }
    is_additive_operand(term).then(|| term.trim().to_string())
}

/// `term + right` with `term + ` removed.
fn leading_term(before: &str, removed: &str, after: &str) -> Option<String> {
    let term = removed.trim_end().strip_suffix('+')?;
    if term.ends_with(['+', '-']) || !opens_term(before) || !starts_operand(after) {
        return None;
    }
    is_additive_operand(term).then(|| term.trim().to_string())
}

/// `true` when `term` is one balanced operand of `+`: identifiers, numbers,
/// calls, members, literals and multiplicative or additive operators only,
/// so dropping it leaves the rest of the sum intact.
fn is_additive_operand(term: &str) -> bool {
    let masked = ts_mask_literals_and_comments(term);
    if masked.trim().is_empty() {
        return false;
    }
    let mut depth = 0usize;
    for c in masked.chars() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                let Some(next) = depth.checked_sub(1) else {
                    return false;
                };
                depth = next;
            }
            _ if depth > 0 => {}
            c if crate::analysis::is_name_letter(c) || c.is_whitespace() => {}
            '_' | '$' | '.' | '"' | '\'' | '`' | '+' | '-' | '*' | '/' | '%' => {}
            _ => return false,
        }
    }
    depth == 0 && !masked.contains("++") && !masked.contains("--")
}

/// Keywords that can end the text before an operand without being one.
const OPERAND_KEYWORDS: [&str; 13] = [
    "return", "typeof", "void", "await", "yield", "case", "in", "of", "new", "delete", "throw",
    "else", "do",
];

/// `true` when `text` ends with one of the operand keywords as a whole word.
fn ends_with_keyword(text: &str) -> bool {
    OPERAND_KEYWORDS.iter().any(|keyword| {
        text.strip_suffix(keyword).is_some_and(|head| {
            !head
                .chars()
                .next_back()
                .is_some_and(|c| crate::analysis::is_name_letter(c) || matches!(c, '_' | '$' | '.'))
        })
    })
}

/// The text before a trailing term ends with a complete operand.
fn ends_operand(before: &str) -> bool {
    let trimmed = before.trim_end();
    !ends_with_keyword(trimmed)
        && trimmed.chars().next_back().is_some_and(|c| {
            crate::analysis::is_name_letter(c)
                || matches!(c, '_' | '$' | ')' | ']' | '"' | '\'' | '`')
        })
}

/// The text before a leading term opens an operand position whose operator
/// binds looser than `+`: `(`, `[`, `,`, `=`, `:`, `?`, `{`, a comparison or
/// logical operator, another binary `+`, or `return`.
fn opens_term(before: &str) -> bool {
    let trimmed = before.trim_end();
    if trimmed.ends_with("++") || trimmed.ends_with("--") {
        return false;
    }
    if trimmed.strip_suffix("return").is_some_and(|head| {
        !head
            .chars()
            .next_back()
            .is_some_and(|c| crate::analysis::is_name_letter(c) || matches!(c, '_' | '$' | '.'))
    }) {
        return true;
    }
    trimmed.chars().next_back().is_some_and(|c| {
        matches!(
            c,
            '(' | '[' | ',' | '=' | ':' | '?' | '{' | '<' | '>' | '&' | '|' | '+'
        )
    })
}

/// The text after a leading term starts an operand.
fn starts_operand(after: &str) -> bool {
    after.trim_start().chars().next().is_some_and(|c| {
        crate::analysis::is_name_letter(c) || matches!(c, '_' | '$' | '(' | '[' | '"' | '\'' | '`')
    })
}

/// The text after a trailing term continues with an operator that binds no
/// tighter than `+`, or ends the expression.
fn closes_term(after: &str) -> bool {
    let rest = after.trim_start();
    if rest.starts_with("**") {
        return false;
    }
    rest.chars().next().is_none_or(|c| {
        matches!(
            c,
            ';' | ',' | ')' | ']' | '}' | ':' | '?' | '+' | '-' | '<' | '>' | '=' | '!' | '&' | '|'
        )
    })
}

/// `true` when parameter `name` holds the call's argument everywhere in the
/// owner body: the body has no nested function (whose parameter could shadow
/// it), never assigns, increments or iterates into `name`, never
/// destructures into it, and declares nothing that mentions it.
pub(crate) fn ts_parameter_is_stable(owner_source: &str, name: &str) -> bool {
    let Some(body) = masked_owner_body(owner_source) else {
        return false;
    };
    if body.contains("=>") || !identifier_offsets(&body, "function").is_empty() {
        return false;
    }
    for keyword in ["let", "const", "var", "catch", "class"] {
        for at in identifier_offsets(&body, keyword) {
            let declarator = &body[at + keyword.len()..];
            // A `catch` binds only inside its parentheses; a bare `catch {`
            // binds nothing, and its arm is not a declarator (#17777).
            let end = if keyword == "catch" {
                match declarator.trim_start().strip_prefix('(') {
                    Some(_) => declarator.find(')').unwrap_or(declarator.len()),
                    None => 0,
                }
            } else {
                // `for (const row of rows(name))` only reads what follows `of`.
                let end = declarator.find(['=', ';']).unwrap_or(declarator.len());
                loop_target_end(&declarator[..end])
            };
            if !identifier_offsets(&declarator[..end], name).is_empty() {
                return false;
            }
        }
    }
    // `for (name of xs)` / `for (name in o)` assign without `=`.
    if identifier_offsets(&body, "for")
        .into_iter()
        .any(|at| loop_assigns(&body[at + "for".len()..], name))
    {
        return false;
    }
    identifier_offsets(&body, name).into_iter().all(|at| {
        let after = body[at + name.len()..].trim_start();
        let before = body[..at].trim_end();
        let increments = after.starts_with("++")
            || after.starts_with("--")
            || before.ends_with("++")
            || before.ends_with("--");
        // `fee! = 0` assigns through a non-null assertion.
        let target = after
            .strip_prefix('!')
            .filter(|rest| !rest.starts_with('='))
            .map_or(after, str::trim_start);
        !increments && !assigns_after(target) && !inside_destructuring_target(&body, at)
    })
}

/// Whether the `for` loop whose header starts `after` the keyword assigns
/// `name` on each round: `for (name of xs)`, `for ([name] in o)`. A counted
/// loop (`for (let i = 0; i < name; i++)`) assigns with an operator, which the
/// caller reads as in any other statement (#21365), and the side after `of`
/// or `in` is only read. A header that is neither counts as an assignment.
fn loop_assigns(after: &str, name: &str) -> bool {
    let mut depth = 0usize;
    let mut end = after.len();
    for (at, c) in after.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    end = at;
                    break;
                }
            }
            ';' if depth == 1 => return false,
            _ => {}
        }
    }
    let header = &after[..end];
    !identifier_offsets(&header[..loop_target_end(header)], name).is_empty()
}

/// Where the target of `target of xs` or `target in o` ends, or the whole
/// text when it is neither.
fn loop_target_end(text: &str) -> usize {
    ["of", "in"]
        .iter()
        .filter_map(|word| identifier_offsets(text, word).first().copied())
        .min()
        .unwrap_or(text.len())
}

/// RIPR-SPEC-0246 rule 3: `true` when the masked text `masked` changes a
/// member of `name` in place: it writes one (`name.k = v`, `name[k] += v`,
/// `name.k++`, `[name.k] = xs`, `for (name.k of xs)`), deletes one
/// (`delete name.k`), calls one (`name.k()`, which hands `name` to the
/// callee as `this`), or hands `name` to
/// `Object.assign` / `Object.defineProperty`. With `any_call`, passing `name`
/// whole to any call counts too, since the callee could write a member.
pub(crate) fn ts_members_written(masked: &str, name: &str, any_call: bool) -> bool {
    identifier_offsets(masked, name).into_iter().any(|at| {
        let before = masked[..at].trim_end();
        if before
            .strip_suffix("delete")
            .is_some_and(|head| !head.ends_with(is_identifier_part))
            || before.ends_with("++")
            || before.ends_with("--")
        {
            return true;
        }
        let after = &masked[at + name.len()..];
        if let Some(rest) = after_member_path(after) {
            let rest = rest.trim_start();
            return rest.starts_with("++")
                || rest.starts_with("--")
                || assigns_after(rest)
                || calls_after(rest)
                || loop_target(rest)
                || inside_destructuring_target(masked, at);
        }
        call_argument_callee(masked, at).is_some_and(|callee| {
            any_call || callee == "Object.assign" || callee == "Object.defineProperty"
        })
    })
}

/// RIPR-SPEC-0246 rule 3: `true` when the masked test body declares the
/// test local `name` once with `const` and every other mention, all after
/// that declaration and inside its block, only reads it: a member read
/// (`name.k`, `name?.k`, `name[k]`, never written, destructured into,
/// looped into, incremented, deleted or called),
/// or a whole argument of `expect`, of a matcher on `expect(...)`
/// (`.toEqual(name)`, `.not.toBe(name)`) or of a call named exactly in
/// `callees` (the owner, its renames and its module-qualified forms). Any
/// other mention (a cast, an alias, an array or object entry, a helper or
/// method call, a callback parameter, a use outside the declaring block)
/// could hand the call another value, so it fails the read.
pub(crate) fn ts_local_only_read(masked: &str, name: &str, callees: &[&str]) -> bool {
    let offsets = identifier_offsets(masked, name);
    let declares = |at: usize| {
        masked[..at]
            .trim_end()
            .strip_suffix("const")
            .is_some_and(|head| !head.ends_with(is_identifier_part))
    };
    let declarations: Vec<usize> = offsets.iter().copied().filter(|&at| declares(at)).collect();
    let [declaration] = declarations[..] else {
        return false;
    };
    offsets.into_iter().all(|at| {
        if at == declaration {
            return true;
        }
        if at < declaration || !inside_declaring_block(masked, declaration, at) {
            return false;
        }
        let before = masked[..at].trim_end();
        if before
            .strip_suffix("delete")
            .is_some_and(|head| !head.ends_with(is_identifier_part))
            || before.ends_with("++")
            || before.ends_with("--")
        {
            return false;
        }
        let after = &masked[at + name.len()..];
        if let Some(rest) = after_member_path(after) {
            let rest = rest.trim_start();
            return !(rest.starts_with("++")
                || rest.starts_with("--")
                || assigns_after(rest)
                || calls_after(rest)
                || loop_target(rest)
                || inside_destructuring_target(masked, at));
        }
        let whole = (before.ends_with('(') || before.ends_with(','))
            && after.trim_start().starts_with([',', ')']);
        whole
            && call_argument_callee(masked, at).is_some_and(|callee| {
                callee == "expect" || callees.contains(&callee) || expect_matcher(masked, callee)
            })
    })
}

/// `true` when the brace depth between `declaration` and `at` never drops
/// below the declaration's own, so the block that declares the name is still
/// open at `at`.
fn inside_declaring_block(masked: &str, declaration: usize, at: usize) -> bool {
    let mut depth = 0isize;
    for c in masked[declaration..at].chars() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

/// `true` when `callee` (a slice of `masked`) is a matcher on `expect(...)`:
/// `.toX`, after any of `.not`, `.resolves` and `.rejects`, directly after
/// the `)` that closes an `expect(` call.
fn expect_matcher(masked: &str, callee: &str) -> bool {
    let Some(path) = callee.strip_prefix('.') else {
        return false;
    };
    let mut segments: Vec<&str> = path.split('.').collect();
    let Some(matcher) = segments.pop() else {
        return false;
    };
    if !matcher.starts_with("to")
        || !segments
            .iter()
            .all(|segment| matches!(*segment, "not" | "resolves" | "rejects"))
    {
        return false;
    }
    let start = (callee.as_ptr() as usize).saturating_sub(masked.as_ptr() as usize);
    let Some(head) = masked.get(..start).map(str::trim_end) else {
        return false;
    };
    if !head.ends_with(')') {
        return false;
    }
    let mut depth = 0usize;
    let Some(open) = head.char_indices().rev().find_map(|(index, c)| {
        match c {
            ')' | ']' | '}' => depth += 1,
            '(' | '[' | '{' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
        None
    }) else {
        return false;
    };
    head[..open]
        .trim_end()
        .strip_suffix("expect")
        .is_some_and(|before| {
            // `foo. expect(x)` is still a member call.
            !before.ends_with(is_identifier_part) && !before.trim_end().ends_with('.')
        })
}

/// `true` when the text after a member path calls it (`name.k()`,
/// `name.k?.()`, `` name.k`t` ``). A method call hands `name` to the callee
/// as `this`, so the callee can write any member of it.
fn calls_after(rest: &str) -> bool {
    rest.starts_with('(') || rest.starts_with("?.(") || rest.starts_with('`')
}

/// `true` when the text after a member path makes it the target of a
/// `for (name.k of xs)` or `for (name.k in o)` loop, which writes it. A
/// plain `name.k in o` test reads the same, so it fails a read too.
fn loop_target(rest: &str) -> bool {
    ["of", "in"].iter().any(|keyword| {
        rest.strip_prefix(keyword)
            .is_some_and(|tail| !tail.starts_with(is_identifier_part))
    })
}

/// The text after a non-empty member path (`.k`, `?.k`, `[e]`, `!`, in any
/// order) at the start of `after`, or `None` when no member follows.
fn after_member_path(after: &str) -> Option<&str> {
    let mut rest = after;
    let mut stepped = false;
    loop {
        let trimmed = rest.trim_start();
        let next = if let Some(tail) = trimmed.strip_prefix("?.") {
            if tail.trim_start().starts_with('(') {
                // `name.k?.()` calls the member; the caller sees the call.
                return stepped.then_some(rest);
            }
            if tail.trim_start().starts_with('[') {
                tail.trim_start()
            } else {
                skip_identifier(tail.trim_start())?
            }
        } else if let Some(tail) = trimmed.strip_prefix('.') {
            skip_identifier(tail.trim_start())?
        } else if trimmed.starts_with('[') {
            let mut depth = 0usize;
            let end = trimmed.char_indices().find_map(|(index, c)| {
                match c {
                    '[' | '(' | '{' => depth += 1,
                    ']' | ')' | '}' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            return Some(index + 1);
                        }
                    }
                    _ => {}
                }
                None
            })?;
            &trimmed[end..]
        } else if trimmed.starts_with('!') && !trimmed.starts_with("!=") {
            &trimmed[1..]
        } else {
            return stepped.then_some(rest);
        };
        stepped = true;
        rest = next;
    }
}

fn skip_identifier(text: &str) -> Option<&str> {
    let end = text
        .char_indices()
        .find(|(_, c)| !is_identifier_part(*c))
        .map_or(text.len(), |(index, _)| index);
    (end > 0).then(|| &text[end..])
}

/// The callee (`f`, `a.b`) of the call whose argument list holds the name at
/// `at` directly (not inside an object, array or nested function), or `None`
/// when the name is no call argument. `if (x)`, `while (x)` and the like are
/// no calls.
fn call_argument_callee(masked: &str, at: usize) -> Option<&str> {
    let mut depth = 0usize;
    let mut open = None;
    for (index, c) in masked[..at].char_indices().rev() {
        match c {
            ')' | ']' | '}' => depth += 1,
            '(' if depth == 0 => {
                open = Some(index);
                break;
            }
            '[' | '{' if depth == 0 => return None,
            '(' | '[' | '{' => depth -= 1,
            ';' if depth == 0 => return None,
            _ => {}
        }
    }
    let head = masked[..open?].trim_end();
    let start = head
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_identifier_part(*c) || *c == '.')
        .last()
        .map(|(index, _)| index)?;
    let callee = &head[start..];
    (!matches!(
        callee,
        "if" | "while" | "for" | "switch" | "catch" | "return" | "typeof" | "await"
    ) && !callee.is_empty())
    .then_some(callee)
}

/// `true` when `after` (the text after a name) opens with an assignment
/// operator: `=`, a compound `op=`, or a logical `&&=` / `||=` / `??=`,
/// however the right-hand side starts (`fee=-0` assigns).
fn assigns_after(after: &str) -> bool {
    // An assignment operator is at most four characters (`>>>=`).
    let Some(equals) = after
        .char_indices()
        .take(4)
        .find(|(_, c)| *c == '=')
        .map(|(i, _)| i)
    else {
        return false;
    };
    let head = &after[..equals];
    let compound = matches!(
        head,
        "" | "+"
            | "-"
            | "*"
            | "/"
            | "%"
            | "**"
            | "<<"
            | ">>"
            | ">>>"
            | "&"
            | "|"
            | "^"
            | "&&"
            | "||"
            | "??"
    );
    compound && !after[equals + 1..].starts_with(['=', '>'])
}

/// `true` when the name at `at` sits inside any brackets or parentheses
/// that an assignment follows before the statement ends (`[fee] = pair`,
/// `[a, [fee]] = x`, `({ a: { fee } } = o)`, `(fee as number) = 0`).
fn inside_destructuring_target(body: &str, at: usize) -> bool {
    let mut depth = 0usize;
    for (index, c) in body[at..].char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                if depth == 0 {
                    // `[x.k] = xs` assigns; `for ([x.k] of xs)` loops into it.
                    let next = body[at + index + 1..].trim_start();
                    if assigns_after(next) || loop_target(next) {
                        return true;
                    }
                } else {
                    depth -= 1;
                }
            }
            ';' if depth == 0 => return false,
            _ => {}
        }
    }
    false
}

/// #7418 / RIPR-SPEC-0248: when `term` is `callee(args)` and `callee` is a
/// same-module function whose body is `return cond ? a : b;` or
/// `if (cond) { return a; } return b;`, bind `callee`'s parameters from the
/// call arguments and fold the selected branch. Anything unreadable fails closed.
pub(crate) fn ts_fold_same_module_call_term(
    term: &str,
    owner: &TypeScriptOwner,
    outer_bindings: &[(String, f64)],
    workspace_root: Option<&Path>,
) -> Option<f64> {
    let (callee, arguments) = parse_simple_call(term)?;
    let module = owner_module_source(owner, workspace_root, &callee)?;
    let function = same_module_function_source(&module, &callee)?;
    if !same_module_call_body_is_readable(&function, &callee, &owner.name) {
        return None;
    }
    let params = function_parameter_names(&function)?;
    if params.len() != arguments.len() {
        return None;
    }
    let source = format!("function {callee}{function}");
    if params
        .iter()
        .any(|name| !ts_parameter_is_stable(&source, name))
    {
        return None;
    }
    let mut bindings = outer_bindings.to_vec();
    for (name, argument) in params.iter().zip(arguments.iter()) {
        let value = fold_numeric_expression(argument, &bindings)?;
        bindings.push((name.clone(), value));
    }
    for word in bindings_for_constant_operands(&function) {
        if bindings.iter().any(|(name, _)| name == &word) {
            continue;
        }
        let value = ts_owner_module_constant_value(&word, owner, workspace_root)?
            .parse::<f64>()
            .ok()?;
        bindings.push((word, value));
    }
    let (condition, when_true, when_false) = conditional_return_branches(&function)?;
    let holds = condition_holds(&condition, &bindings)?;
    let branch = if holds { when_true } else { when_false };
    fold_numeric_expression(&branch, &bindings)
}

fn owner_module_source(
    owner: &TypeScriptOwner,
    workspace_root: Option<&Path>,
    callee: &str,
) -> Option<String> {
    if let Some(root) = workspace_root
        && let Ok(Some(bytes)) =
            crate::analysis::committed_source::read_source_bytes(root, &owner.file)
        && let Some(text) =
            super::decode_source_bytes(bytes).map(super::bounded_read::normalize_crlf)
        && same_module_function_source(&text, callee).is_some()
    {
        return Some(text);
    }
    owner.source_text.as_deref().and_then(|source| {
        same_module_function_source(source, callee)
            .is_some()
            .then(|| source.to_string())
    })
}

fn parse_simple_call(term: &str) -> Option<(String, Vec<String>)> {
    let trimmed = term.trim();
    let open = trimmed.find('(')?;
    let callee = trimmed[..open].trim();
    if callee.is_empty() || callee.contains('.') {
        return None;
    }
    let close = trimmed.rfind(')')?;
    if close <= open {
        return None;
    }
    let arguments = split_top_level_commas(trimmed.get(open + 1..close)?);
    Some((callee.to_string(), arguments))
}

fn split_top_level_commas(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut depth = 0usize;
    for (index, c) in text.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(text[start..index].trim().to_string());
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(text[start..].trim().to_string());
    parts
}

fn same_module_function_source(module: &str, name: &str) -> Option<String> {
    let masked = ts_mask_literals_and_comments(module);
    let mut depth = 0i64;
    let mut start_line = None;
    for (index, line) in masked.lines().enumerate() {
        let trimmed = line.trim();
        if depth == 0 && starts_function_decl(trimmed, name) {
            start_line = Some(index);
        }
        if start_line.is_some() {
            depth += trimmed.matches('{').count() as i64;
            depth -= trimmed.matches('}').count() as i64;
            if depth == 0 && trimmed.contains('}') {
                let lines: Vec<&str> = module.lines().collect();
                let start = start_line?;
                let header = lines[start];
                let open = header.find('(')?;
                let close = header[open + 1..].find(')')? + open + 1;
                let params = &header[open..=close];
                let body: String = lines[start..=index].join("\n");
                let body = body.find('{').map(|at| &body[at..]).unwrap_or("");
                return Some(format!("{params} {body}"));
            }
        }
    }
    None
}

fn starts_function_decl(line: &str, name: &str) -> bool {
    let trimmed = line.trim_start();
    for prefix in ["function ", "export function ", "export async function "] {
        let Some(rest) = trimmed.strip_prefix(prefix) else {
            continue;
        };
        if !rest.starts_with(name) {
            continue;
        }
        let after = rest[name.len()..].chars().next();
        if !matches!(after, None | Some('(') | Some('<') | Some(' ')) {
            continue;
        }
        return true;
    }
    false
}

fn if_then_return_branches(body: &str) -> Option<(String, String, String)> {
    let lines: Vec<&str> = body.lines().map(str::trim).collect();
    let start = lines
        .iter()
        .position(|line| line.starts_with("if (") || line.starts_with("if("))?;
    let header = lines[start];
    if header.contains("else") {
        return None;
    }
    let condition = if header.contains('{') {
        header
            .trim_start_matches("if")
            .trim()
            .strip_prefix('(')?
            .split_once('{')
            .map(|(head, _)| head.strip_suffix(')').unwrap_or(head).trim())?
            .to_string()
    } else {
        header
            .trim_start_matches("if")
            .trim()
            .strip_prefix('(')?
            .strip_suffix(')')?
            .trim()
            .to_string()
    };
    let mut depth = 0i32;
    let mut true_expr = None;
    for line in lines.iter().skip(start) {
        depth += line.matches('{').count() as i32;
        depth -= line.matches('}').count() as i32;
        if depth == 1 {
            if let Some(expression) = return_statement_expression(line) {
                true_expr = Some(expression.to_string());
            } else if !line.is_empty() && *line != "{" {
                return None;
            }
        }
        if depth == 0 && line.contains('}') {
            break;
        }
    }
    let false_expr = lines
        .iter()
        .skip(start + 1)
        .find_map(|line| return_statement_expression(line).map(str::to_string))?;
    Some((condition, true_expr?, false_expr))
}

fn function_parameter_names(function: &str) -> Option<Vec<String>> {
    let open = function.find('(')?;
    let close = function[open + 1..].find(')')? + open + 1;
    let params = function[open + 1..close].trim();
    if params.is_empty() {
        return Some(Vec::new());
    }
    Some(
        params
            .split(',')
            .filter_map(|param| Some(param.split(':').next()?.trim().to_string()))
            .collect(),
    )
}

fn same_module_call_body_is_readable(function: &str, callee: &str, owner_name: &str) -> bool {
    let Some(body) = masked_owner_body(&format!("function x{function}")) else {
        return false;
    };
    if body.contains("=>") || !identifier_offsets(&body, "function").is_empty() {
        return false;
    }
    let call_needle = format!("{callee}(");
    if body.matches(&call_needle).count() > 0 {
        return false;
    }
    let owner_call = format!("{owner_name}(");
    !body.contains(&owner_call)
}

fn bindings_for_constant_operands(function: &str) -> Vec<String> {
    let Some(body) = masked_owner_body(&format!("function x{function}")) else {
        return Vec::new();
    };
    body.split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == '$'))
        .filter(|word| is_constant_shaped_operand(word))
        .map(str::to_string)
        .collect()
}

fn conditional_return_branches(function: &str) -> Option<(String, String, String)> {
    let body = masked_owner_body(&format!("function x{function}"))?;
    if let Some((condition, when_true, when_false)) = ternary_return_branches(&body) {
        return Some((condition, when_true, when_false));
    }
    if_then_return_branches(&body)
}

fn ternary_return_branches(body: &str) -> Option<(String, String, String)> {
    let line = body
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("return ") && line.contains('?'))?;
    let expression = line.strip_prefix("return ")?.trim_end_matches(';').trim();
    let masked = super::classifier::ts_mask_keeping_byte_offsets(expression);
    if masked.len() != expression.len() {
        return None;
    }
    let mut depth = 0usize;
    let mut question = None;
    let mut colon = None;
    for (at, c) in masked.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.checked_sub(1)?,
            '?' if depth == 0 => {
                if question.is_some() {
                    return None;
                }
                question = Some(at);
            }
            ':' if depth == 0 && question.is_some() => {
                if colon.is_some() {
                    return None;
                }
                colon = Some(at);
            }
            _ => {}
        }
    }
    let (question, colon) = (question?, colon?);
    let condition = expression.get(..question)?.trim().to_string();
    let when_true = expression.get(question + 1..colon)?.trim().to_string();
    let when_false = expression.get(colon + 1..)?.trim().to_string();
    Some((condition, when_true, when_false))
}

fn return_statement_expression(trimmed: &str) -> Option<&str> {
    let expression = trimmed.strip_prefix("return ")?.strip_suffix(';')?.trim();
    (!expression.is_empty()).then_some(expression)
}

fn condition_holds(condition: &str, bindings: &[(String, f64)]) -> Option<bool> {
    const OPERATORS: [&str; 8] = [">=", "<=", "===", "!==", "==", "!=", ">", "<"];
    let without = condition.replace("!==", "  ").replace("!=", "  ");
    if without.contains(['&', '|', '!', '(', ')', '?']) {
        return None;
    }
    let (left, operator, right) = OPERATORS.iter().find_map(|operator| {
        condition
            .split_once(operator)
            .map(|(left, right)| (left.trim(), *operator, right.trim()))
    })?;
    let lhs = operand_numeric_value(left, bindings)?;
    let rhs = operand_numeric_value(right, bindings)?;
    comparison_holds(operator, lhs, rhs)
}

fn operand_numeric_value(operand: &str, bindings: &[(String, f64)]) -> Option<f64> {
    if let Some(value) = numeric_literal_value(operand).and_then(|v| v.parse::<f64>().ok()) {
        return Some(value);
    }
    bindings
        .iter()
        .find(|(name, _)| name == operand)
        .map(|(_, value)| *value)
}

fn comparison_holds(operator: &str, lhs: f64, rhs: f64) -> Option<bool> {
    let epsilon = 1e-9 * lhs.abs().max(rhs.abs()).max(1.0);
    Some(match operator {
        "===" | "==" => (lhs - rhs).abs() <= epsilon,
        "!==" | "!=" => (lhs - rhs).abs() > epsilon,
        ">=" => lhs - rhs >= -epsilon,
        ">" => lhs - rhs > epsilon,
        "<=" => rhs - lhs >= -epsilon,
        "<" => rhs - lhs > epsilon,
        _ => return None,
    })
}
