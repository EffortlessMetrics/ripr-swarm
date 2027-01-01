//! A ternary condition an earlier early-exit guard already decides (#18937).
//!
//! `if (!hash || hash === "#") { return input; }` followed by
//! `hash === "" ? "" : "#" + hash` leaves the `""` arm dead for every input
//! that reaches the ternary: past the guard `hash` is truthy and not `"#"`,
//! so `hash === ""` is always false. An exact oracle on the live arm therefore
//! does not discriminate an edit to the condition or to its dead arm (ufo's
//! surviving Stryker mutants 989/991/992). This reader names that shape only
//! on proof; anything it cannot settle keeps the ladder verdict.

/// The guard-decided ternary on the changed line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GuardDecidedCondition {
    /// The ternary condition as written on the old side.
    pub(crate) condition: String,
    /// The early-exit guard condition that decides it.
    pub(crate) guard: String,
    /// The value the old condition always takes past the guard.
    pub(crate) decided: bool,
}

/// Facts past an early-exit guard: the guarded variable is truthy and
/// strictly unequal to each literal in `excluded`.
#[derive(Clone, Debug, Default)]
struct GuardFacts {
    truthy: bool,
    excluded: Vec<String>,
    guard_text: String,
}

/// `Some` when the changed line (1-based `line` in the owner's file, at
/// `source_start_line` in `source`) holds a ternary whose old condition an
/// earlier top-level early-exit guard in the same owner decides, and the
/// edit from `old` to `new` touches only that condition or its dead arm.
/// The live arm, the text before the condition and any reassignment of the
/// guarded variable between guard and ternary all decline.
pub(crate) fn guard_decided_condition(
    source: &str,
    source_start_line: usize,
    line: usize,
    old: &str,
    new: &str,
) -> Option<GuardDecidedCondition> {
    let changed = line.checked_sub(source_start_line)?;
    let lines: Vec<&str> = source.lines().collect();
    if lines.get(changed).map(|text| text.trim()) != Some(new.trim()) {
        return None;
    }
    let old_ternary = Ternary::parse(old)?;
    let new_ternary = Ternary::parse(new)?;
    // The guarded variable and its old condition come from the old side.
    let (variable, old_condition) = old_ternary.condition.clone();
    let facts = earlier_guard_facts(&lines, changed, &variable)?;
    let decided = old_condition.decided_value(&facts)?;
    // The new condition must be decided identically past the guard: a
    // flipped or reachable replacement can take the other arm on inputs
    // that reach the line, so an exact oracle may discriminate it.
    let (new_variable, new_condition) = &new_ternary.condition;
    let new_is_literal = matches!(new_condition, Condition::Literal(_));
    if !new_is_literal && new_variable != &variable {
        return None;
    }
    if new_condition.decided_value(&facts)? != decided {
        return None;
    }
    // Executable text before the condition on the changed line must not
    // write the guarded variable (`hash = ""; return hash === "" ? ...`).
    if reassigns(&old_ternary.prefix, &variable) {
        return None;
    }
    // The live arm must be byte-identical: an edit there is a real change.
    let (old_live, new_live) = if decided {
        (&old_ternary.then_arm, &new_ternary.then_arm)
    } else {
        (&old_ternary.else_arm, &new_ternary.else_arm)
    };
    if old_live != new_live || old_ternary.prefix != new_ternary.prefix {
        return None;
    }
    // Nothing but the condition or the dead arm may differ.
    let (old_dead, new_dead) = if decided {
        (&old_ternary.else_arm, &new_ternary.else_arm)
    } else {
        (&old_ternary.then_arm, &new_ternary.then_arm)
    };
    if old_ternary.condition_text == new_ternary.condition_text && old_dead == new_dead {
        return None;
    }
    Some(GuardDecidedCondition {
        condition: old_ternary.condition_text.clone(),
        guard: facts.guard_text,
        decided,
    })
}

/// A parsed single ternary: text before the condition, the condition span,
/// the `?`/`:` arms and any trailing text after the else arm.
struct Ternary {
    prefix: String,
    condition_text: String,
    condition: (String, Condition),
    then_arm: String,
    else_arm: String,
}

impl Ternary {
    fn parse(line: &str) -> Option<Self> {
        let code = line.trim().strip_suffix(';').unwrap_or(line.trim());
        let question = find_top_level(code, '?')?;
        // `?.` and `??` are not ternaries.
        if code[question..].starts_with("?.") || code[question..].starts_with("??") {
            return None;
        }
        let colon = find_ternary_colon(code, question + 1)?;
        let before = &code[..question];
        let (cond_start, condition) = Condition::parse(before)?;
        Some(Ternary {
            prefix: code[..cond_start].to_string(),
            condition_text: code[cond_start..question].trim().to_string(),
            condition,
            then_arm: code[question + 1..colon].trim().to_string(),
            else_arm: code[colon + 1..].trim().to_string(),
        })
    }
}

/// A condition this reader can decide: `V === "lit"`, `V !== "lit"`, the
/// literal on the left, a bare `V` / `!V`, or a boolean literal.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Condition {
    Compare {
        variable: String,
        literal: String,
        negated: bool,
    },
    Bare {
        variable: String,
        negated: bool,
    },
    Literal(bool),
}

impl Condition {
    /// `(byte start of the condition, parsed condition)` within the text
    /// before the ternary `?`.
    fn parse(before: &str) -> Option<(usize, (String, Condition))> {
        let trimmed = before.trim_end();
        // A boolean-literal condition (`false ? ...`, the 989 mutant side).
        for literal in ["false", "true"] {
            if let Some(start) = trimmed.rfind(literal) {
                let after = &trimmed[start + literal.len()..];
                if after.trim().is_empty()
                    && trimmed[..start].chars().last().is_none_or(|c| {
                        !(crate::analysis::is_name_letter(c) || matches!(c, '_' | '$' | '.'))
                    })
                {
                    let value = literal == "true";
                    // The variable is read from the other side by the caller
                    // only for the old side; a literal has no variable.
                    return Some((start, (String::new(), Condition::Literal(value))));
                }
            }
        }
        if let Some(operator) = find_outside_quotes(trimmed, &["===", "!=="]) {
            let (op_start, negated) = operator;
            let left = &trimmed[..op_start];
            let right = trimmed[op_start + 3..].trim();
            if let (Some((start, variable)), Some(literal)) =
                (identifier_end(left), string_literal(right))
            {
                if !prefix_is_boundary(trimmed, start) {
                    return None;
                }
                return Some((
                    start,
                    (
                        variable.clone(),
                        Condition::Compare {
                            variable,
                            literal,
                            negated,
                        },
                    ),
                ));
            }
            if let (Some(literal), Some((_, variable))) =
                (string_literal(left), identifier_start(right))
            {
                if !prefix_is_boundary(trimmed, op_start.saturating_sub(left.trim().len())) {
                    return None;
                }
                return Some((
                    op_start.saturating_sub(left.trim().len()),
                    (
                        variable.clone(),
                        Condition::Compare {
                            variable,
                            literal,
                            negated,
                        },
                    ),
                ));
            }
            return None;
        }
        // A loose comparison the strict-equality branch did not claim
        // (`==`, `!=`, `<=`, `>=`, a lone `<`/`>`) is not a bare variable:
        // cutting the segment at its `=` would misread the right operand
        // as one and let a guard on that operand decide the comparison.
        if has_loose_comparison(trimmed) {
            return None;
        }
        // Bare `V` or `!V` as the whole condition segment.
        let segment_start = trimmed
            .rfind(|c: char| ['=', '(', ',', ';'].contains(&c))
            .map(|index| index + 1)
            .unwrap_or(0);
        let segment = trimmed[segment_start..].trim();
        let (negated, name) = match segment.strip_prefix('!') {
            Some(rest) => (true, rest.trim()),
            None => (false, segment),
        };
        if is_identifier_path(name) {
            let start = segment_start
                + (trimmed[segment_start..].len() - trimmed[segment_start..].trim_start().len());
            return Some((
                start,
                (
                    name.to_string(),
                    Condition::Bare {
                        variable: name.to_string(),
                        negated,
                    },
                ),
            ));
        }
        None
    }

    fn decided_value(&self, facts: &GuardFacts) -> Option<bool> {
        match self {
            Condition::Literal(value) => Some(*value),
            Condition::Bare { negated, .. } => facts.truthy.then_some(!negated),
            Condition::Compare {
                literal, negated, ..
            } => {
                // `literal` is the decoded string content, so "null" and
                // "undefined" here are ordinary non-empty (truthy) strings,
                // not nullish values; only "" is excluded by truthiness.
                let excluded = facts.excluded.iter().any(|each| each == literal)
                    || (literal.is_empty() && facts.truthy);
                // A non-empty string literal can only equal a truthy value
                // when it is not excluded; that case is undecided.
                excluded.then_some(*negated)
            }
        }
    }
}

/// Facts from the first top-level early-exit guard on `variable` before the
/// changed line, or `None` when no such guard decides it or the variable is
/// reassigned between the guard and the changed line.
fn earlier_guard_facts(lines: &[&str], changed: usize, variable: &str) -> Option<GuardFacts> {
    if variable.is_empty() {
        return None;
    }
    let masked = strip_comments(lines);
    let lines: Vec<&str> = masked.iter().map(String::as_str).collect();
    let mut depth = 0i32;
    let mut index = 0usize;
    let mut found: Option<(GuardFacts, usize)> = None;
    while index < changed {
        let line = lines[index];
        let line_depth = depth;
        depth += brace_delta(line);
        let trimmed = line.trim();
        // A guard that is the braceless body of an outer `if` runs only
        // conditionally, so it decides nothing unconditionally.
        let conditionally_nested = lines[..index]
            .iter()
            .rev()
            .find(|each| !each.trim().is_empty())
            .is_some_and(|prev| {
                let prev = prev.trim();
                (prev.starts_with("if (") || prev.starts_with("if("))
                    && !prev.contains('{')
                    && !prev.ends_with(';')
            });
        if line_depth == 1
            && !conditionally_nested
            && (trimmed.starts_with("if (") || trimmed.starts_with("if("))
            && let Some((condition, guard_end)) = early_exit_guard(&lines, index, changed)
            && let Some(facts) = facts_from_guard(&condition, variable)
        {
            found = Some((
                GuardFacts {
                    guard_text: condition,
                    ..facts
                },
                guard_end,
            ));
        }
        index += 1;
    }
    let (facts, guard_end) = found?;
    // A reassignment of the variable after the guard voids its facts, and
    // an intervening call may write it through a closure, so it declines.
    for line in &lines[guard_end + 1..changed] {
        if reassigns(line, variable) || has_call(line) {
            return None;
        }
    }
    // The changed line itself must sit at the owner's top level.
    let mut depth = 0i32;
    for line in &lines[..changed] {
        depth += brace_delta(line);
    }
    (depth == 1).then_some(facts)
}

fn facts_from_guard(condition: &str, variable: &str) -> Option<GuardFacts> {
    let mut facts = GuardFacts::default();
    let mut any = false;
    for term in split_top_level_or(condition) {
        let term = term
            .trim()
            .trim_start_matches('(')
            .trim_end_matches(')')
            .trim();
        if let Some(rest) = term.strip_prefix('!') {
            if rest.trim() == variable {
                facts.truthy = true;
                any = true;
                continue;
            }
            return None;
        }
        if let Some((op_start, negated)) = find_outside_quotes(term, &["===", "!=="]) {
            let left = term[..op_start].trim();
            let right = term[op_start + 3..].trim();
            let literal = if left == variable {
                string_literal(right)?
            } else if right == variable {
                string_literal(left)?
            } else {
                return None;
            };
            if negated {
                // `V !== "lit"` exiting means past the guard `V === "lit"`,
                // which this reader does not turn into exclusions.
                return None;
            }
            facts.excluded.push(literal);
            any = true;
            continue;
        }
        if term == variable {
            // `if (V) return;` leaves `V` falsy past the guard.
            return None;
        }
        return None;
    }
    any.then_some(facts)
}

/// `(condition text, last line index of the guard)` when the `if` at `start`
/// early-exits (`return`/`throw`) as its first statement.
fn early_exit_guard(lines: &[&str], start: usize, limit: usize) -> Option<(String, usize)> {
    let first = lines[start].trim();
    let open = first.find('(')?;
    let (condition, after) = balanced_parens(first, open)?;
    let rest = after.trim();
    if rest.starts_with('{') {
        // Block form: the first body line must early-exit and the block
        // must close before the changed line.
        let mut depth = brace_delta(lines[start]);
        if depth <= 0 {
            // Opens and closes on the guard line: inspect its inner text.
            let line = lines[start];
            let inner = match (line.find('{'), line.rfind('}')) {
                (Some(open), Some(close)) if open < close => line[open + 1..close].trim(),
                _ => return None,
            };
            return is_early_exit(inner).then_some((condition, start));
        }
        let mut index = start + 1;
        let mut first_body: Option<&str> = None;
        while index < limit {
            let body = lines[index].trim();
            if first_body.is_none() && !body.is_empty() {
                first_body = Some(body);
            }
            depth += brace_delta(lines[index]);
            if depth <= 0 {
                let exits = first_body.is_some_and(is_early_exit);
                return exits.then_some((condition, index));
            }
            index += 1;
        }
        return None;
    }
    // Single-line form: `if (...) return ...;`
    is_early_exit(rest).then_some((condition, start))
}

fn reassigns(line: &str, variable: &str) -> bool {
    // A write to any receiver prefix (`parsed = ...` for `parsed.hash`),
    // a destructuring write (`[hash] = ...`), or the full path all count.
    let mut targets: Vec<&str> = vec![variable];
    let mut prefix = variable;
    while let Some((head, _)) = prefix.rsplit_once('.') {
        targets.push(head);
        prefix = head;
    }
    if targets.iter().any(|target| reassigns_exact(line, target)) {
        return true;
    }
    // A destructuring write binds the variable without naming it as an
    // assignment target, so inspect the pattern side of the write. The
    // pattern may be parenthesized (`({ hash } = source)`), carry a
    // declaration keyword, or write a member (`[parsed.hash] = pair`).
    let trimmed = line.trim();
    let pattern = trimmed
        .strip_prefix("let ")
        .or_else(|| trimmed.strip_prefix("const "))
        .or_else(|| trimmed.strip_prefix("var "))
        .unwrap_or(trimmed)
        .trim_start()
        .trim_start_matches('(')
        .trim_start();
    (pattern.starts_with('[') || pattern.starts_with('{'))
        && pattern.split(['=', ';']).next().is_some_and(|lhs| {
            lhs.split(|c: char| {
                !(crate::analysis::is_name_letter(c) || matches!(c, '_' | '$' | '.'))
            })
            .any(|part| {
                !part.is_empty()
                    && (targets.contains(&part) || variable.rsplit('.').next() == Some(part))
            })
        })
}

fn reassigns_exact(line: &str, variable: &str) -> bool {
    let trimmed = line.trim();
    // `V =`, `V +=`, `let/const/var V`, `V++`/`V--` (but not `V ===`/`V ==`).
    if let Some(rest) = trimmed.strip_prefix(variable) {
        let rest = rest.trim_start();
        if rest.starts_with('=') && !rest.starts_with("==") && !rest.starts_with("=>") {
            return true;
        }
        if ["+=", "-=", "*=", "/=", "&&=", "||=", "??=", "++", "--"]
            .iter()
            .any(|op| rest.starts_with(op))
        {
            return true;
        }
    }
    if ["let ", "const ", "var "].iter().any(|keyword| {
        trimmed
            .strip_prefix(keyword)
            .is_some_and(|rest| rest.trim_start().starts_with(variable))
    }) {
        return true;
    }
    // An assignment nested on the line (`f = () => { hash = ""; }`).
    trimmed.match_indices(variable).any(|(index, _)| {
        let before_ok = index == 0
            || !trimmed[..index].chars().last().is_some_and(|c| {
                crate::analysis::is_name_letter(c) || matches!(c, '_' | '$' | '.')
            });
        let rest = trimmed[index + variable.len()..].trim_start();
        before_ok
            && ((rest.starts_with('=') && !rest.starts_with("==") && !rest.starts_with("=>"))
                || ["&&=", "||=", "??=", "+=", "-=", "*=", "/="]
                    .iter()
                    .any(|op| rest.starts_with(op)))
    })
}

fn brace_delta(line: &str) -> i32 {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut delta = 0i32;
    for ch in line.chars() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '{' => delta += 1,
            '}' => delta -= 1,
            _ => {}
        }
    }
    delta
}

/// The condition inside the parens opening at `open`, plus the text after
/// the matching close paren.
fn balanced_parens(text: &str, open: usize) -> Option<(String, String)> {
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, ch) in text.char_indices().skip_while(|(i, _)| *i < open) {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((
                        text[open + 1..index].to_string(),
                        text[index + 1..].to_string(),
                    ));
                }
            }
            _ => {}
        }
    }
    None
}

fn split_top_level_or(condition: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut start = 0usize;
    let chars: Vec<(usize, char)> = condition.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        let (index, ch) = chars[i];
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '(' => depth += 1,
            ')' => depth -= 1,
            '|' if depth == 0 && chars.get(i + 1).is_some_and(|(_, next)| *next == '|') => {
                parts.push(condition[start..index].to_string());
                start = index + 2;
                i += 2;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    parts.push(condition[start..].to_string());
    parts
}

fn find_top_level(code: &str, needle: char) -> Option<usize> {
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, ch) in code.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ if ch == needle && depth == 0 => return Some(index),
            _ => {}
        }
    }
    None
}

fn find_ternary_colon(code: &str, from: usize) -> Option<usize> {
    let mut depth = 0i32;
    let mut ternary = 0i32;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, ch) in code.char_indices().skip_while(|(i, _)| *i < from) {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '?' if depth == 0 => ternary += 1,
            ':' if depth == 0 => {
                if ternary == 0 {
                    return Some(index);
                }
                ternary -= 1;
            }
            _ => {}
        }
    }
    None
}

/// `(byte start, is !==)` of the first `===`/`!==` outside quotes.
fn find_outside_quotes(text: &str, operators: &[&str]) -> Option<(usize, bool)> {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, ch) in text.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        if matches!(ch, '"' | '\'' | '`') {
            quote = Some(ch);
            continue;
        }
        for operator in operators {
            if text[index..].starts_with(operator) {
                return Some((index, *operator == "!=="));
            }
        }
    }
    None
}

/// The decoded text of a string literal spanning the whole token, if it is
/// one (`"a"`, `'a'` or an interpolation-free template).
fn string_literal(token: &str) -> Option<String> {
    let token = token.trim();
    let first = token.chars().next()?;
    if !matches!(first, '"' | '\'' | '`') || token.len() < 2 {
        return None;
    }
    let mut decoded = String::new();
    let mut chars = token.char_indices();
    let _ = chars.next();
    let mut escaped = false;
    for (index, ch) in chars {
        if escaped {
            decoded.push('\\');
            decoded.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == first {
            // The closing quote must end the token.
            return (index == token.len() - 1 && !(first == '`' && decoded.contains("${")))
                .then_some(decoded);
        }
        decoded.push(ch);
    }
    None
}

/// The identifier path at the end of `text` (`hash`, `parsed.hash`), with
/// its byte start in `text`.
fn identifier_end(text: &str) -> Option<(usize, String)> {
    let trimmed = text.trim_end();
    let start = trimmed
        .char_indices()
        .rev()
        .find(|(_, c)| !(*c).is_alphanumeric() && !matches!(c, '_' | '$' | '.'))
        .map(|(index, c)| index + c.len_utf8())
        .unwrap_or(0);
    let name = &trimmed[start..];
    is_identifier_path(name).then(|| (start, name.to_string()))
}

/// The identifier path at the start of `text`, with its byte start in
/// `text`.
fn identifier_start(text: &str) -> Option<(usize, String)> {
    let trimmed = text.trim_start();
    let offset = text.len() - trimmed.len();
    let end = trimmed
        .find(|c: char| !(crate::analysis::is_name_letter(c) || matches!(c, '_' | '$' | '.')))
        .unwrap_or(trimmed.len());
    let name = &trimmed[..end];
    is_identifier_path(name).then(|| (offset, name.to_string()))
}

/// The text before a comparison must end at a statement/assignment
/// boundary and contain no logical operator, so the comparison is the
/// whole ternary condition rather than one operand of a compound one.
fn prefix_is_boundary(text: &str, start: usize) -> bool {
    let Some(prefix) = text.get(..start) else {
        return false;
    };
    if prefix.contains("||") || prefix.contains("&&") {
        return false;
    }
    let prefix = prefix.trim_end();
    if prefix.is_empty() {
        return true;
    }
    if ['=', '(', ',', ';', '{', ':'].contains(&prefix.chars().last().unwrap_or(' ')) {
        return true;
    }
    ["return", "throw", "case"]
        .iter()
        .any(|word| prefix == *word || prefix.ends_with(&format!(" {word}")))
}

fn is_early_exit(text: &str) -> bool {
    let text = text.trim_start();
    ["return", "throw"].iter().any(|word| {
        text == *word
            || text
                .strip_prefix(word)
                .is_some_and(|rest| rest.starts_with(|c: char| c.is_whitespace() || c == ';'))
    })
}

/// Whether `text` holds a loose comparison (`==`, `!=`, `<=`, `>=`, a
/// lone `<`/`>`) outside quotes. The strict `===`/`!==` case is claimed
/// by the caller before this is consulted.
fn has_loose_comparison(text: &str) -> bool {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut chars = text.char_indices().peekable();
    while let Some((_, ch)) = chars.next() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '<' | '>' => return true,
            '=' | '!' if chars.peek().is_some_and(|(_, next)| *next == '=') => return true,
            _ => {}
        }
    }
    false
}

fn has_call(line: &str) -> bool {
    // A control keyword's own parens are not a call, but a call sharing
    // the line still counts: `if (flag) reset();` may write the guarded
    // variable through a closure, so it must decline like any other call.
    line.char_indices().any(|(index, ch)| {
        if ch != '(' || index == 0 {
            return false;
        }
        let callee: String = line[..index]
            .chars()
            .rev()
            .take_while(|c| crate::analysis::is_name_letter(c) || matches!(c, '_' | '$'))
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        !callee.is_empty()
            && !["if", "for", "while", "switch", "catch", "return"].contains(&callee.as_str())
    })
}

/// Lines with `//` and `/* */` comment text blanked (line count kept), so
/// commented-out code is never read as a guard, a write or a brace.
fn strip_comments(lines: &[&str]) -> Vec<String> {
    let mut in_block = false;
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        let mut masked = String::with_capacity(line.len());
        let mut quote: Option<char> = None;
        let mut escaped = false;
        let mut chars = line.chars().peekable();
        while let Some(ch) = chars.next() {
            if in_block {
                if ch == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    in_block = false;
                    masked.push_str("  ");
                } else {
                    masked.push(' ');
                }
                continue;
            }
            if let Some(open) = quote {
                masked.push(ch);
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == open {
                    quote = None;
                }
                continue;
            }
            match ch {
                '"' | '\'' | '`' => {
                    quote = Some(ch);
                    masked.push(ch);
                }
                '/' if chars.peek() == Some(&'/') => break,
                '/' if chars.peek() == Some(&'*') => {
                    chars.next();
                    in_block = true;
                    masked.push_str("  ");
                }
                _ => masked.push(ch),
            }
        }
        out.push(masked);
    }
    out
}

fn is_identifier_path(name: &str) -> bool {
    !name.is_empty()
        && name.split('.').all(|part| {
            !part.is_empty()
                && part
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphabetic() || matches!(c, '_' | '$'))
                && part
                    .chars()
                    .all(|c| crate::analysis::is_name_letter(c) || matches!(c, '_' | '$'))
        })
}
