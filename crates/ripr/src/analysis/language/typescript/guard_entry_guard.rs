//! A changed line inside an `if` arm that no related test call enters (#8569).
//!
//! `if (coupon === "HALF") { total = total / 3; }` runs its body only when
//! the call's `coupon` is `"HALF"`. When every related test calls the owner
//! with literal inputs that provably leave the guard untaken, the changed
//! line never executes under the suite, so a strong oracle elsewhere in the
//! test passes on both versions: reach plus a strong oracle does not
//! discriminate the change. This is the TypeScript counterpart of the Rust
//! guard-entry rule (RIPR-SPEC-0263) and the Python guarded-arm gate.
//!
//! The rule only withdraws credit, and only on proof. A condition it cannot
//! read (member access, calls, a rebound or defaulted parameter, a computed
//! or non-literal argument) is `None`, which never excludes a call, so the
//! existing verdict stands. This module reads structure and evaluates
//! literals; which calls a test makes is the classifier's glue.

use super::{ts_mask_literals_and_comments, ts_parameter_is_stable};

/// One condition an enclosing block needs (`want == true`) or needs to be
/// false (`want == false`, an `else` arm) for the changed line to run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GuardCondition {
    pub(crate) text: String,
    pub(crate) want: bool,
}

impl GuardCondition {
    /// The condition as a reader would write the arm's guard.
    pub(crate) fn display(&self) -> String {
        if self.want {
            self.text.clone()
        } else {
            format!("!({})", self.text)
        }
    }
}

/// A literal value a test passes or a guard compares against.
#[derive(Clone, Debug, PartialEq)]
enum Lit {
    Num(f64),
    Str(String),
    Bool(bool),
    Null,
    Undef,
}

impl Lit {
    fn truthy(&self) -> bool {
        match self {
            Lit::Num(n) => *n != 0.0,
            Lit::Str(s) => !s.is_empty(),
            Lit::Bool(b) => *b,
            Lit::Null | Lit::Undef => false,
        }
    }

    fn nullish(&self) -> bool {
        matches!(self, Lit::Null | Lit::Undef)
    }

    fn same_kind(&self, other: &Lit) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

/// The final throw of a function that first returns its nonzero argument.
/// The throw runs only when the early return is *not* taken. Its caller
/// checks that the isolated diff changed just the thrown Error message.
pub(crate) fn isolated_throw_after_return(
    source: &str,
    start_line: usize,
    line: usize,
    changed: &str,
    name: &str,
    params: &[String],
) -> Option<GuardCondition> {
    let [param] = params else { return None };
    // The evaluator reads `undefined` as a literal before looking up bindings.
    if param == "undefined" || line.checked_sub(start_line) != Some(2) {
        return None;
    }
    let mut lines = source.lines().map(str::trim);
    let header = lines.next()?;
    let header = header.strip_prefix("export ").unwrap_or(header);
    let signature = format!("function {name}({param}: number)");
    let tail = header.strip_prefix(&signature)?.trim();
    if !matches!(tail, "{" | ": number {") {
        return None;
    }
    let guard = lines.next()?.strip_prefix("if")?.trim_start();
    let (condition, statement) = guard.strip_prefix('(')?.split_once(')')?;
    let (left, right) = condition.split_once("!==")?;
    if left.trim() != param
        || right.trim() != "0"
        || statement.trim() != format!("return {param};")
        || lines.next()? != changed.trim()
        || !changed.trim_start().starts_with("throw new Error(")
        || lines.next()? != "}"
        || lines.next().is_some()
    {
        return None;
    }
    Some(GuardCondition {
        text: condition.trim().to_owned(),
        want: false,
    })
}

/// The `if` / `else if` / `else` conditions enclosing the changed line, from
/// the owner's own source, or `None` when the line is not exactly located or
/// sits under no readable conditional arm.
pub(crate) fn enclosing_conditions(
    owner_source: &str,
    start_line: usize,
    changed_line: usize,
    line_text: &str,
) -> Option<Vec<GuardCondition>> {
    let wanted = line_text.trim();
    // A line that opens with `}` closes a block the scan would count as
    // still open, and CRLF text shifts the byte offsets the scan relies on.
    if wanted.is_empty() || wanted.starts_with('}') || owner_source.contains('\r') {
        return None;
    }
    let lines: Vec<&str> = owner_source.lines().collect();
    // Located by position only: a deleted line's text is gone from the new
    // side, and another identical line elsewhere is not the changed one.
    let index = changed_line
        .checked_sub(start_line)
        .filter(|at| lines.get(*at).is_some_and(|line| line.trim() == wanted))?;
    let line_start: usize = lines[..index].iter().map(|line| line.len() + 1).sum();

    if body_declares_methods(owner_source) {
        return None;
    }
    let masked = ts_mask_literals_and_comments(owner_source);
    let original: Vec<char> = owner_source.chars().collect();
    let masked_chars: Vec<char> = masked.chars().collect();
    if original.len() != masked_chars.len() {
        return None;
    }
    // Character offset of the changed line's start. Lines were split on
    // `\n` (a `\r` stays in the line), so byte math matches char math only
    // for ASCII; any other text is refused.
    if !owner_source.is_ascii() {
        return None;
    }
    let target = line_start.min(original.len());

    let mut stack: Vec<Block> = Vec::new();
    // Conditions a following `else` arm inherits from the block just closed.
    let mut chain: Option<Vec<GuardCondition>> = None;
    let mut closing_conditions: Vec<Vec<GuardCondition>> = Vec::new();
    let mut segment_start = 0usize;
    let mut parens = 0usize;
    for (at, c) in masked_chars.iter().enumerate().take(target) {
        match c {
            '(' => parens += 1,
            ')' => parens = parens.saturating_sub(1),
            ';' if parens == 0 => {
                if let Some(block) = stack.last_mut().filter(|block| block.switch.is_some()) {
                    let segment: String = masked_chars[segment_start..at].iter().collect();
                    let segment_original: String = original[segment_start..at].iter().collect();
                    let rest = absorb_clause(block, &segment, &segment_original);
                    let rest = segment[rest..].trim_start();
                    block.terminal = !has_label_word(rest) && ends_clause(rest);
                }
                chain = None;
                segment_start = at + 1;
            }
            '{' if parens == 0 => {
                let mut header: String = masked_chars[segment_start..at].iter().collect();
                let mut header_original: String = original[segment_start..at].iter().collect();
                if let Some(block) = stack.last_mut().filter(|block| block.switch.is_some()) {
                    let rest = absorb_clause(block, &header, &header_original);
                    header = header[rest..].to_string();
                    header_original = header_original[rest..].to_string();
                }
                let switch = switch_discriminant(&header, &header_original);
                let (conditions, next_chain) =
                    block_conditions(&header, &header_original, chain.take().unwrap_or_default());
                closing_conditions.push(next_chain);
                stack.push(Block::new(conditions, switch));
                segment_start = at + 1;
            }
            '}' if parens == 0 => {
                stack.pop()?;
                if let Some(parent) = stack.last_mut() {
                    parent.terminal = false;
                }
                chain = closing_conditions.pop().filter(|next| !next.is_empty());
                segment_start = at + 1;
            }
            _ => {}
        }
    }
    // A segment still open at the line start means the line continues a
    // statement or sits in an unbalanced scan; refuse rather than guess.
    if parens != 0 || stack.is_empty() {
        return None;
    }
    // A braceless `if (c)` / `else if (c)` / `else` head that directly
    // precedes the line makes the line that arm's one-statement body. Any
    // other text before the line (a loop head, a nested braceless `if`, a
    // continued expression) reads no extra condition, which only withdraws
    // exclusions.
    // A braceless head guards one statement, not a whole line: a line that
    // holds a second statement (`a = 1; b = 2;`) is left unguarded.
    let mut pending: String = masked_chars[segment_start..target].iter().collect();
    let mut pending_original: String = original[segment_start..target].iter().collect();
    if let Some(block) = stack.last_mut().filter(|block| block.switch.is_some()) {
        // A label on the changed line itself opens a clause the scan has not
        // seen, so the clause in hand is not the line's.
        let line = masked.lines().nth(index).unwrap_or_default();
        if has_label_word(line) {
            return None;
        }
        let rest = absorb_clause(block, &pending, &pending_original);
        pending = pending[rest..].to_string();
        pending_original = pending_original[rest..].to_string();
    }
    if !pending.trim().is_empty() && is_one_statement(&masked, index) {
        let (conditions, _) = block_conditions(
            &pending,
            &pending_original,
            chain.take().unwrap_or_default(),
        );
        if !conditions.is_empty() {
            stack.push(Block::new(conditions, None));
        }
    }
    let conditions: Vec<GuardCondition> = stack
        .into_iter()
        .flat_map(|block| {
            let case = block
                .case_cond
                .map(|text| GuardCondition { text, want: true });
            block.conditions.into_iter().chain(case)
        })
        .collect();
    (!conditions.is_empty()).then_some(conditions)
}

/// One open `{ .. }` block while scanning toward the changed line.
struct Block {
    conditions: Vec<GuardCondition>,
    /// The identifier a `switch (d)` block dispatches on.
    switch: Option<String>,
    /// The previous clause of a switch cannot fall into the next label.
    terminal: bool,
    /// `d === label` for the clause the scan is in, when it is the only
    /// way in (a lone, reachable-only-by-dispatch `case` label).
    case_cond: Option<String>,
}
impl Block {
    fn new(conditions: Vec<GuardCondition>, switch: Option<String>) -> Self {
        Block {
            conditions,
            switch,
            terminal: true,
            case_cond: None,
        }
    }
}

/// `d` for a block header `switch (d)` whose discriminant is one identifier.
fn switch_discriminant(masked: &str, original: &str) -> Option<String> {
    let body = masked.trim();
    let rest = body.strip_prefix("switch")?;
    if rest.starts_with(is_identifier_char) {
        return None;
    }
    let lead = masked.len() - masked.trim_start().len();
    let open = body.find('(')?;
    let close = body.rfind(')')?;
    if !body["switch".len()..open].trim().is_empty() || !body[close + 1..].trim().is_empty() {
        return None;
    }
    let name = original[lead + open + 1..lead + close].trim();
    (!name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(is_identifier_char))
    .then(|| name.to_string())
}

/// Read the `case X:` / `default:` labels that open `masked` (with `original`
/// the same span), set the switch block's clause condition, and return the
/// byte offset where the clause's statements begin. A lone `case` label with
/// a literal value, reached only after a clause that cannot fall through,
/// sets `d === value`; anything else clears it.
fn absorb_clause(block: &mut Block, masked: &str, original: &str) -> usize {
    let mut at = 0usize;
    let (mut labels, mut bad, mut value) = (0usize, false, None::<String>);
    loop {
        let skip = masked[at..].len() - masked[at..].trim_start().len();
        let start = at + skip;
        let word = if starts_with_word(&masked[start..], "case") {
            "case"
        } else if starts_with_word(&masked[start..], "default") {
            "default"
        } else {
            break;
        };
        let Some(colon) = masked[start + word.len()..].find(':') else {
            bad = true;
            break;
        };
        let colon = start + word.len() + colon;
        labels += 1;
        if word == "case" {
            if masked[start + 4..colon].contains('?') {
                bad = true;
            }
            value = Some(original[start + 4..colon].trim().to_string());
        } else {
            value = None;
        }
        at = colon + 1;
    }
    // Without `;` several clauses share one segment (`case 'a': foo() case
    // 'b': bar()`); a label past the first statement opens a clause this scan
    // cannot place, so nothing is known about the clause in hand.
    if has_label_word(&masked[at..]) {
        block.case_cond = None;
        block.terminal = false;
        return at;
    }
    if labels == 0 {
        return 0;
    }
    block.case_cond = match (&block.switch, labels, bad, block.terminal, value) {
        (Some(d), 1, false, true, Some(value)) if is_literal_label(&value) => {
            Some(format!("{d} === {value}"))
        }
        _ => None,
    };
    block.terminal = false;
    at
}

fn has_label_word(text: &str) -> bool {
    contains_word(text, "case") || contains_word(text, "default")
}

fn is_literal_label(text: &str) -> bool {
    let quoted = |q: char| {
        text.len() >= 2
            && text.starts_with(q)
            && text.ends_with(q)
            && !text[1..text.len() - 1].contains([q, '\\'])
    };
    quoted('\'')
        || quoted('"')
        || (!text.is_empty()
            && text
                .trim_start_matches('-')
                .chars()
                .all(|c| c.is_ascii_digit())
            && !text.trim_start_matches('-').is_empty())
}

/// Whether a clause's last statement leaves the switch or loop, so the next
/// label is not entered by falling through.
fn ends_clause(statement: &str) -> bool {
    ["break", "return", "throw", "continue"]
        .iter()
        .any(|word| starts_with_word(statement, word))
}

fn starts_with_word(text: &str, word: &str) -> bool {
    text.strip_prefix(word)
        .is_some_and(|rest| !rest.starts_with(is_identifier_char))
}

fn contains_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(at, _)| {
        !text[..at].ends_with(is_identifier_char)
            && !text[at + word.len()..].starts_with(is_identifier_char)
    })
}

/// Whether the masked line at `index` holds at most one statement: no `;`
/// outside parentheses other than a final one.
fn is_one_statement(masked: &str, index: usize) -> bool {
    let Some(line) = masked.lines().nth(index) else {
        return false;
    };
    let line = line.trim();
    let body = line.strip_suffix(';').unwrap_or(line);
    let mut parens = 0usize;
    for c in body.chars() {
        match c {
            '(' | '[' | '{' => parens += 1,
            ')' | ']' | '}' => parens = parens.saturating_sub(1),
            ';' if parens == 0 => return false,
            _ => {}
        }
    }
    true
}

/// The conditions a block with `header` needs, and the chain a directly
/// following `else` inherits. `masked` and `original` are the same span
/// (equal length, ASCII), so offsets read in one index the other.
fn block_conditions(
    masked: &str,
    original: &str,
    inherited: Vec<GuardCondition>,
) -> (Vec<GuardCondition>, Vec<GuardCondition>) {
    let none = (Vec::new(), Vec::new());
    let lead = masked.len() - masked.trim_start().len();
    let body_masked = masked[lead..].trim_end();
    let body_original = &original[lead..lead + body_masked.len()];
    // Drop `keyword` and following whitespace from both spans.
    let mut m = body_masked;
    let mut o = body_original;
    let mut is_else = false;
    if let Some(rest) = m.strip_prefix("else")
        && !rest.starts_with(is_identifier_char)
    {
        is_else = true;
        let cut = m.len() - rest.trim_start().len();
        m = &m[cut..];
        o = &o[cut..];
        if m.is_empty() {
            return (inherited, Vec::new());
        }
    }
    let Some(after) = m.strip_prefix("if") else {
        return none;
    };
    if after.starts_with(is_identifier_char) {
        return none;
    }
    let cut = m.len() - after.trim_start().len();
    let m = &m[cut..];
    let o = &o[cut..];
    if !m.starts_with('(') {
        return none;
    }
    let mut depth = 0usize;
    let mut close = None;
    for (at, c) in m.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(at);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(close) = close.filter(|close| m[close + 1..].trim().is_empty()) else {
        return none;
    };
    let condition = strip_comments(o[1..close].trim()).trim().to_string();
    if condition.is_empty() {
        return none;
    }
    let mut needs = if is_else { inherited } else { Vec::new() };
    let mut next = needs.clone();
    needs.push(GuardCondition {
        text: condition.clone(),
        want: true,
    });
    next.push(GuardCondition {
        text: condition,
        want: false,
    });
    (needs, next)
}

fn is_identifier_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '$'
}

/// Remove `//` and `/* */` comments (outside quotes) from condition text.
fn strip_comments(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut quote: Option<char> = None;
    let mut at = 0usize;
    while at < chars.len() {
        let c = chars[at];
        if let Some(open) = quote {
            out.push(c);
            if c == '\\' && at + 1 < chars.len() {
                out.push(chars[at + 1]);
                at += 1;
            } else if c == open {
                quote = None;
            }
        } else if matches!(c, '\'' | '"' | '`') {
            quote = Some(c);
            out.push(c);
        } else if c == '/' && chars.get(at + 1) == Some(&'/') {
            while at < chars.len() && chars[at] != '\n' {
                at += 1;
            }
            continue;
        } else if c == '/' && chars.get(at + 1) == Some(&'*') {
            at += 2;
            while at + 1 < chars.len() && !(chars[at] == '*' && chars[at + 1] == '/') {
                at += 1;
            }
            at += 2;
            out.push(' ');
            continue;
        } else {
            out.push(c);
        }
        at += 1;
    }
    out
}

/// Whether the owner's body declares a method, getter or nested function
/// (`run(coupon) { .. }`): its parameters can shadow the owner's, so a guard
/// condition naming one is not about the owner's parameter.
fn body_declares_methods(owner_source: &str) -> bool {
    let masked = ts_mask_literals_and_comments(owner_source);
    let chars: Vec<char> = masked.chars().collect();
    // Skip the owner's own header: the first `{` at paren depth 0.
    let mut parens = 0usize;
    let mut start = None;
    for (at, c) in chars.iter().enumerate() {
        match c {
            '(' => parens += 1,
            ')' => parens = parens.saturating_sub(1),
            '{' if parens == 0 => {
                start = Some(at + 1);
                break;
            }
            _ => {}
        }
    }
    let Some(start) = start else {
        return true;
    };
    let mut at = start;
    while at < chars.len() {
        if chars[at] == ')' {
            let mut next = at + 1;
            while next < chars.len() && chars[next].is_whitespace() {
                next += 1;
            }
            if opens_body_after_paren(&chars, next) {
                // Walk back to the matching `(` and the word before it.
                let mut depth = 0usize;
                let mut open = None;
                for k in (start..=at).rev() {
                    match chars[k] {
                        ')' => depth += 1,
                        '(' => {
                            depth -= 1;
                            if depth == 0 {
                                open = Some(k);
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                let Some(open) = open else {
                    return true;
                };
                let mut k = open;
                while k > start && chars[k - 1].is_whitespace() {
                    k -= 1;
                }
                let stop = k;
                while k > start && is_identifier_char(chars[k - 1]) {
                    k -= 1;
                }
                let word: String = chars[k..stop].iter().collect();
                if !matches!(word.as_str(), "if" | "for" | "while" | "switch" | "catch") {
                    return true;
                }
            }
        }
        at += 1;
    }
    false
}

/// Whether a body `{` follows the `)` that ends just before `next`: directly,
/// or after a `: ReturnType` annotation (`run(c: string): () => void {`). The
/// annotation is scanned structurally with paren, bracket and angle depth: a
/// `{` at depth 0 before a `;`, a `}` or an unmatched `)` opens the body. A
/// ternary arm such as `c ? f(x) : {..}` is over-refused, which is safe.
fn opens_body_after_paren(chars: &[char], next: usize) -> bool {
    match chars.get(next) {
        Some('{') => true,
        Some(':') => {
            let (mut parens, mut brackets, mut angles) = (0usize, 0usize, 0usize);
            let mut at = next + 1;
            while at < chars.len() {
                let c = chars[at];
                // `=>` in a function type is not a closing angle bracket.
                if c == '=' && chars.get(at + 1) == Some(&'>') {
                    at += 2;
                    continue;
                }
                let nested = parens + brackets + angles > 0;
                match c {
                    '(' => parens += 1,
                    ')' if parens == 0 => return false,
                    ')' => parens -= 1,
                    '[' => brackets += 1,
                    ']' => brackets = brackets.saturating_sub(1),
                    '<' => angles += 1,
                    '>' => angles = angles.saturating_sub(1),
                    '{' if !nested => return true,
                    ';' | '}' if !nested => return false,
                    _ => {}
                }
                at += 1;
            }
            false
        }
        _ => false,
    }
}

/// What the owner's parameter list shows: per parameter, whether it has a
/// default. `None` when the list cannot be read against `params`.
pub(crate) fn parameter_defaults(owner_source: &str, params: &[String]) -> Option<Vec<bool>> {
    let masked = ts_mask_literals_and_comments(owner_source);
    let open = masked.find('(')?;
    let mut depth = 0usize;
    let mut end = None;
    for (at, c) in masked[open..].char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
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
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    for (at, c) in list.char_indices() {
        match c {
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&list[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    if !list[start..].trim().is_empty() {
        parts.push(&list[start..]);
    }
    if parts.len() != params.len() {
        return None;
    }
    let mut defaults = Vec::new();
    for (part, name) in parts.iter().zip(params) {
        let part = part.trim();
        let ident: String = part
            .chars()
            .take_while(|c| is_identifier_char(*c))
            .collect();
        if ident != *name {
            return None;
        }
        // A default `= v` after the optional annotation; `=>` inside a type
        // is not one.
        let has_default = part.match_indices('=').any(|(at, _)| {
            let after = &part[at + 1..];
            !after.starts_with(['>', '=']) && !part[..at].ends_with(['=', '!'])
        });
        defaults.push(has_default);
    }
    Some(defaults)
}

/// How a destructured property gets its value when the call omits it.
#[derive(Clone, Debug, PartialEq)]
enum PropDefault {
    /// No default: the binding is `undefined`.
    Absent,
    Literal(Lit),
    /// A default the reader cannot evaluate (`Infinity`, another binding).
    Unknown,
}

#[derive(Clone, Debug)]
struct OptionProp {
    key: String,
    local: String,
    default: PropDefault,
}

/// A destructured options parameter, `{ a, b = 1, c: d } = {}`: the local
/// bindings it introduces and the literal object a call must pass to set them.
#[derive(Clone, Debug)]
pub(crate) struct OptionsParameter {
    index: usize,
    /// The whole parameter defaults to `{}`, so an omitted argument is legal.
    empty_default: bool,
    props: Vec<OptionProp>,
}

impl OptionsParameter {
    /// `local`'s value for a call whose argument at this position is
    /// `argument` (`None` when omitted); `None` when it cannot be read.
    fn value_of(&self, prop: &OptionProp, argument: Option<&str>) -> Option<Lit> {
        let supplied = match argument.map(str::trim) {
            // Omitted or explicit `undefined` applies the `= {}` default;
            // without one, destructuring throws and nothing is known.
            None | Some("undefined") => {
                if !self.empty_default {
                    return None;
                }
                None
            }
            Some(text) => object_property(text, &prop.key)?,
        };
        match supplied {
            Some(literal) if literal != Lit::Undef => Some(literal),
            // A missing key and an explicit `undefined` both apply the default.
            _ => match &prop.default {
                PropDefault::Absent => Some(Lit::Undef),
                PropDefault::Literal(literal) => Some(literal.clone()),
                PropDefault::Unknown => None,
            },
        }
    }
}

/// The owner's parameter list when it holds a destructured options object:
/// per-position plain names (empty for an options position) and default
/// flags, plus the options parameters. `None` for anything it cannot read
/// exactly (rest, nested defaults it cannot place, type annotations beyond a
/// plain name, decorators), or when no parameter is destructured.
pub(crate) struct ParameterShapes {
    pub(crate) names: Vec<String>,
    pub(crate) defaults: Vec<bool>,
    pub(crate) options: Vec<OptionsParameter>,
}

pub(crate) fn parameter_shapes(owner_source: &str) -> Option<ParameterShapes> {
    let masked = ts_mask_literals_and_comments(owner_source);
    // The masked text lines up byte for byte with the source only when no
    // multi-byte character was replaced.
    if masked.len() != owner_source.len() {
        return None;
    }
    let open = masked.find('(')?;
    // A decorator or a call before the parameter list is not the header.
    if !header_prefix_is_binding(&masked[..open]) {
        return None;
    }
    let ranges = parameter_part_ranges(&masked, open)?;
    let after_list = ranges.close + 1;
    let chars: Vec<char> = masked[after_list..].chars().collect();
    let mut next = 0usize;
    while next < chars.len() && chars[next].is_whitespace() {
        next += 1;
    }
    let arrow = chars.get(next) == Some(&'=') && chars.get(next + 1) == Some(&'>');
    if !arrow && !opens_body_after_paren(&chars, next) {
        return None;
    }
    let mut shapes = ParameterShapes {
        names: Vec::new(),
        defaults: Vec::new(),
        options: Vec::new(),
    };
    for (index, (start, end)) in ranges.parts.iter().enumerate() {
        let part = owner_source[*start..*end].trim();
        if part.starts_with("...") {
            return None;
        }
        // A `this` parameter is erased from the call's positional arguments.
        if part.starts_with("this") && !part["this".len()..].starts_with(is_identifier_char) {
            return None;
        }
        if part.starts_with('{') {
            shapes.options.push(options_parameter(part, index)?);
            shapes.names.push(String::new());
            shapes.defaults.push(true);
            continue;
        }
        let ident: String = part
            .chars()
            .take_while(|c| is_identifier_char(*c))
            .collect();
        if ident.is_empty() || ident.starts_with(|c: char| c.is_ascii_digit()) {
            return None;
        }
        shapes.defaults.push(part_has_default(part));
        shapes.names.push(ident);
    }
    (!shapes.options.is_empty()).then_some(shapes)
}

/// `const f = async (` / `export default async function f(` style prefixes:
/// words, `=`, `*`, `<generics>` and `export`, with no call, decorator or
/// block before the parameter list.
fn header_prefix_is_binding(prefix: &str) -> bool {
    !prefix.contains(['@', ';', '{', '(', ')'])
}

struct ParameterRanges {
    /// Byte index of the `)` that closes the list.
    close: usize,
    /// Byte ranges of each top-level parameter within the source.
    parts: Vec<(usize, usize)>,
}

/// Split the parenthesized list that opens at `open` into parameter ranges.
fn parameter_part_ranges(masked: &str, open: usize) -> Option<ParameterRanges> {
    let mut depth = 0usize;
    let mut close = None;
    for (at, c) in masked[open..].char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    close = Some(open + at);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let list_start = open + 1;
    let list = &masked[list_start..close];
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    let mut previous = ' ';
    for (at, c) in list.char_indices() {
        match c {
            '(' | '[' | '{' | '<' => depth += 1,
            // The `>` of an `=>` inside a type does not close an angle.
            '>' if previous == '=' => {}
            ')' | ']' | '}' | '>' => depth = depth.checked_sub(1)?,
            ',' if depth == 0 => {
                parts.push((list_start + start, list_start + at));
                start = at + 1;
            }
            _ => {}
        }
        previous = c;
    }
    if depth != 0 {
        return None;
    }
    if !list[start..].trim().is_empty() {
        parts.push((list_start + start, list_start + list.len()));
    }
    Some(ParameterRanges { close, parts })
}

/// A default `= v` after the optional annotation; `=>` inside a type is not
/// one.
fn part_has_default(part: &str) -> bool {
    part.match_indices('=').any(|(at, _)| {
        let after = &part[at + 1..];
        !after.starts_with(['>', '=']) && !part[..at].ends_with(['=', '!'])
    })
}

/// Parse `{ a, b = 1, c: d = 2 } = {}` (optionally `: Name` annotated).
fn options_parameter(part: &str, index: usize) -> Option<OptionsParameter> {
    let mut depth = 0usize;
    let mut close = None;
    let mut quote: Option<char> = None;
    for (at, c) in part.char_indices() {
        if let Some(open) = quote {
            if c == open {
                quote = None;
            }
            continue;
        }
        match c {
            '\'' | '"' | '`' => quote = Some(c),
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    close = Some(at);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let mut rest = part[close + 1..].trim();
    if let Some(annotation) = rest.strip_prefix(':') {
        let name_len = annotation
            .trim_start()
            .chars()
            .take_while(|c| is_identifier_char(*c))
            .count();
        if name_len == 0 {
            return None;
        }
        let annotation = annotation.trim_start();
        rest = annotation[name_len..].trim();
    }
    let empty_default = match rest {
        "" => false,
        _ => {
            let value = rest.strip_prefix('=')?;
            if value.trim() != "{}" {
                return None;
            }
            true
        }
    };
    let body = &part[1..close];
    let items: Vec<&str> = match split_top_level(body, ",") {
        Some(items) => items,
        None => vec![body],
    };
    let mut props: Vec<OptionProp> = Vec::new();
    for item in items {
        let item = item.trim();
        if item.is_empty() || item.starts_with("...") {
            continue;
        }
        let key: String = item
            .chars()
            .take_while(|c| is_identifier_char(*c))
            .collect();
        if key.is_empty() || key.starts_with(|c: char| c.is_ascii_digit()) {
            return None;
        }
        let after = item[key.len()..].trim();
        let (local, default_text) = if after.is_empty() {
            (key.clone(), None)
        } else if let Some(default) = after.strip_prefix('=').filter(|d| !d.starts_with('=')) {
            (key.clone(), Some(default))
        } else if let Some(renamed) = after.strip_prefix(':') {
            let renamed = renamed.trim();
            if renamed.starts_with(['{', '[']) {
                // A nested pattern introduces bindings this reader leaves
                // unreadable.
                continue;
            }
            let local: String = renamed
                .chars()
                .take_while(|c| is_identifier_char(*c))
                .collect();
            if local.is_empty() || local.starts_with(|c: char| c.is_ascii_digit()) {
                return None;
            }
            let tail = renamed[local.len()..].trim();
            if tail.is_empty() {
                (local, None)
            } else {
                let default = tail.strip_prefix('=').filter(|d| !d.starts_with('='))?;
                (local, Some(default))
            }
        } else {
            return None;
        };
        if props.iter().any(|prop| prop.local == local) {
            return None;
        }
        let default = match default_text {
            None => PropDefault::Absent,
            Some(text) => match parse_literal(text) {
                Some(literal) => PropDefault::Literal(literal),
                // A later default can write an earlier binding.
                None if default_may_assign(text) => return None,
                None => PropDefault::Unknown,
            },
        };
        props.push(OptionProp {
            key,
            local,
            default,
        });
    }
    Some(OptionsParameter {
        index,
        empty_default,
        props,
    })
}

/// Whether a default expression could assign a binding (`x = v`, `x += v`,
/// `x++`); comparison operators and `=>` do not.
fn default_may_assign(text: &str) -> bool {
    if text.contains("++") || text.contains("--") {
        return true;
    }
    let chars: Vec<char> = text.chars().collect();
    chars.iter().enumerate().any(|(at, c)| {
        *c == '='
            && chars.get(at + 1) != Some(&'=')
            && chars.get(at + 1) != Some(&'>')
            && !matches!(
                at.checked_sub(1).and_then(|before| chars.get(before)),
                Some('=' | '!' | '<' | '>')
            )
    })
}

/// `Object.prototype` members a destructuring default reads through the
/// prototype when the literal has no own key.
const INHERITED_KEYS: [&str; 12] = [
    "constructor",
    "toString",
    "toLocaleString",
    "valueOf",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "__proto__",
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
];

/// The literal a test writes for `key` in an object-literal argument:
/// `Some(None)` when the key is absent, `Some(Some(v))` when set to the
/// literal `v`, and `None` when the argument is not a plain object literal or
/// the key's value cannot be read (a spread, computed key, accessor, method,
/// duplicate or non-literal value could set it).
fn object_property(text: &str, key: &str) -> Option<Option<Lit>> {
    if INHERITED_KEYS.contains(&key) {
        return None;
    }
    let text = text.trim();
    let inner = text.strip_prefix('{')?.strip_suffix('}')?;
    // `{ a } + { b }`-style text is not one literal.
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for c in inner.chars() {
        if let Some(open) = quote {
            if c == open {
                quote = None;
            }
            continue;
        }
        match c {
            '\'' | '"' | '`' => quote = Some(c),
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    if depth != 0 || quote.is_some() {
        return None;
    }
    let entries: Vec<&str> = match split_top_level(inner, ",") {
        Some(entries) => entries,
        None => vec![inner],
    };
    let mut found: Option<Option<Lit>> = None;
    for entry in entries {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        if entry.starts_with("...") || entry.starts_with('[') {
            return None;
        }
        let (name, rest) =
            if let Some(quote) = entry.chars().next().filter(|c| matches!(c, '\'' | '"')) {
                let close = entry[1..].find(quote)? + 1;
                // An escaped key is not compared raw.
                if entry[1..close].contains('\\') {
                    return None;
                }
                (entry[1..close].to_string(), entry[close + 1..].trim())
            } else {
                let name: String = entry
                    .chars()
                    .take_while(|c| is_identifier_char(*c))
                    .collect();
                if name.is_empty() {
                    return None;
                }
                let rest = entry[name.len()..].trim();
                (name, rest)
            };
        let value = if rest.is_empty() {
            // Shorthand `{ key }`: the value is another binding.
            None
        } else if let Some(value) = rest.strip_prefix(':') {
            Some(value)
        } else {
            // A method, getter or setter (`get key() {}`, `key() {}`).
            return None;
        };
        // `__proto__: v` sets the prototype, not a property.
        if name == "__proto__" {
            return None;
        }
        if name != key {
            continue;
        }
        if found.is_some() {
            return None;
        }
        let literal = parse_literal(value?)?;
        found = Some(Some(literal));
    }
    Some(found.unwrap_or(None))
}

/// One owner call's argument bindings, read from literal arguments.
pub(crate) struct CallInputs<'a> {
    pub(crate) owner_source: &'a str,
    pub(crate) params: &'a [String],
    pub(crate) defaults: &'a [bool],
    /// Destructured options parameters (`{ a = 1 } = {}`), by position.
    pub(crate) options: &'a [OptionsParameter],
    pub(crate) arguments: &'a [String],
}

impl CallInputs<'_> {
    fn lookup(&self, name: &str) -> Option<Lit> {
        let Some(index) = self.params.iter().position(|param| param == name) else {
            return self.lookup_option(name);
        };
        if !ts_parameter_is_stable(self.owner_source, name) {
            return None;
        }
        match self.arguments.get(index) {
            // An explicit `undefined` applies a parameter's default.
            Some(argument) => parse_literal(argument).filter(|literal| {
                *literal != Lit::Undef || !self.defaults.get(index).copied().unwrap_or(true)
            }),
            None if !self.defaults.get(index).copied().unwrap_or(true) => Some(Lit::Undef),
            None => None,
        }
    }

    /// The runtime shape of parameter `name` for this call, read from a
    /// literal argument; `None` for anything computed or rebound.
    fn shape(&self, name: &str) -> Option<Shape> {
        // A shadowed `Array` would make `Array.isArray` something else.
        if self.params.iter().any(|param| param == "Array")
            || owner_may_shadow_array(self.owner_source)
        {
            return None;
        }
        if let Some(literal) = self.lookup(name) {
            return Some(Shape::Prim(literal));
        }
        let index = self.params.iter().position(|param| param == name)?;
        if !ts_parameter_is_stable(self.owner_source, name) {
            return None;
        }
        argument_shape(self.arguments.get(index)?)
    }

    /// The value a destructured options property takes for this call.
    fn lookup_option(&self, name: &str) -> Option<Lit> {
        let (options, prop) = self
            .options
            .iter()
            .find_map(|options| Some((options, options.props.iter().find(|p| p.local == name)?)))?;
        if !ts_parameter_is_stable(self.owner_source, name) {
            return None;
        }
        options.value_of(
            prop,
            self.arguments
                .get(options.index)
                .map(|argument| argument.as_str()),
        )
    }

    /// `Some(false)` when `condition` is provably false for this call and
    /// `Some(true)` when provably true; `None` when unreadable.
    fn evaluate(&self, condition: &str) -> Option<bool> {
        self.evaluate_at(condition, 0)
    }

    fn evaluate_at(&self, condition: &str, depth: usize) -> Option<bool> {
        if depth > MAX_DEPTH {
            return None;
        }
        let condition = condition.trim();
        // A ternary (or optional chain) changes precedence.
        if condition.contains('?') {
            return None;
        }
        if let Some(parts) = split_top_level(condition, "||") {
            return or_of(parts.iter().map(|part| self.evaluate_at(part, depth + 1)));
        }
        if let Some(parts) = split_top_level(condition, "&&") {
            return and_of(parts.iter().map(|part| self.evaluate_at(part, depth + 1)));
        }
        if let Some(inner) = strip_outer_parens(condition) {
            return self.evaluate_at(inner, depth + 1);
        }
        if let Some(rest) = condition.strip_prefix('!')
            && !rest.starts_with('=')
        {
            // `!x === y` negates `x` first, not the comparison.
            if has_top_level_comparison(rest) {
                return None;
            }
            return self.evaluate_at(rest, depth + 1).map(|value| !value);
        }
        for operator in ["===", "!==", "==", "!=", "<=", ">=", "<", ">"] {
            if let Some((left, right)) = split_once_top_level(condition, operator) {
                // Carry the strict-only policy through operand grouping.
                let allow_typeof = !matches!(operator, "==" | "!=");
                let left = self.operand(left, 0, allow_typeof)?;
                let right = self.operand(right, 0, allow_typeof)?;
                return compare(&left, operator, &right);
            }
        }
        self.operand(condition, 0, true).map(|value| value.truthy())
    }

    fn operand(&self, text: &str, depth: usize, allow_typeof: bool) -> Option<Lit> {
        if depth > MAX_DEPTH {
            return None;
        }
        let text = text.trim();
        if let Some(inner) = strip_outer_parens(text) {
            return self.operand(inner, depth + 1, allow_typeof);
        }
        if let Some(literal) = parse_literal(text) {
            return Some(literal);
        }
        if let Some(name) = text
            .strip_prefix("Array.isArray(")
            .and_then(|rest| rest.strip_suffix(')'))
            .map(str::trim)
            .filter(|name| is_plain_identifier(name))
        {
            return match self.shape(name)? {
                Shape::Array => Some(Lit::Bool(true)),
                _ => Some(Lit::Bool(false)),
            };
        }
        if is_typeof_expression(text) {
            if !allow_typeof {
                return None;
            }
            let name = text["typeof".len()..].trim();
            if !is_plain_identifier(name) {
                return None;
            }
            let kind = match self.shape(name)? {
                Shape::Prim(Lit::Num(_)) => "number",
                Shape::Prim(Lit::Str(_)) => "string",
                Shape::Prim(Lit::Bool(_)) => "boolean",
                Shape::Prim(Lit::Undef) => "undefined",
                Shape::Prim(Lit::Null) | Shape::Array | Shape::Object => "object",
                Shape::Function => "function",
            };
            return Some(Lit::Str(kind.to_string()));
        }
        if !text.is_empty()
            && text.chars().all(is_identifier_char)
            && !text.starts_with(|c: char| c.is_ascii_digit())
        {
            return self.lookup(text);
        }
        None
    }
}

/// Whether `inputs` provably keep one arm closed: some needed condition is
/// provably the opposite of what the arm needs.
pub(crate) fn call_excludes_arm(inputs: &CallInputs<'_>, conditions: &[GuardCondition]) -> bool {
    // A spread argument shifts every later position.
    if inputs
        .arguments
        .iter()
        .any(|argument| argument.trim_start().starts_with("..."))
    {
        return false;
    }
    conditions
        .iter()
        .any(|condition| inputs.evaluate(&condition.text) == Some(!condition.want))
}

fn has_top_level_comparison(text: &str) -> bool {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for c in text.chars() {
        if let Some(open) = quote {
            if c == open {
                quote = None;
            }
            continue;
        }
        match c {
            '\'' | '"' | '`' => quote = Some(c),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '=' | '<' | '>' if depth == 0 => return true,
            _ => {}
        }
    }
    false
}

/// How many word-bounded `name` references the masked test text holds.
/// The call reader parses the raw text, so a call it cannot read (a comment
/// between the name and `(`) or one it reads inside a literal makes the two
/// counts differ, and the guard then keeps the ladder verdict (#16435 review).
pub(crate) fn owner_reference_count(masked: &str, name: &str) -> usize {
    if name.is_empty() {
        return 0;
    }
    masked
        .match_indices(name)
        .filter(|(at, _)| {
            !masked[..*at]
                .chars()
                .next_back()
                .is_some_and(is_identifier_char)
                && !masked[at + name.len()..]
                    .chars()
                    .next()
                    .is_some_and(is_identifier_char)
        })
        .count()
}

/// The registration text with its leading registration root spelled `test`
/// (#16435). Extraction already proved that root is a known runner
/// registration, so a renamed root (`import { test as t } from 'vitest'`) is
/// read like the `test` it binds. Only the outer callee is rewritten: a
/// nested call through the alias is still an unknown call.
pub(crate) fn registration_root_as_test(registration: &str) -> String {
    let end = registration
        .find(|c: char| !is_identifier_char(c))
        .unwrap_or(registration.len());
    if end == 0 {
        return registration.to_string();
    }
    format!("test{}", &registration[end..])
}

/// Whether every call-shaped identifier in the (masked) test text is one of
/// `allowed`, and every member call hangs off an owner namespace receiver,
/// a test-framework object, or an already-checked call result. Any other
/// call could be a file-local helper that reaches the owner with an input
/// the test text does not show.
pub(crate) fn calls_only_allowed(test_text: &str, allowed: &[&str], receivers: &[String]) -> bool {
    let masked = ts_mask_literals_and_comments(test_text);
    let chars: Vec<char> = masked.chars().collect();
    // `ns['owner'](..)` / `ns[key](..)`: a bracket-indexed call hides its
    // callee from the identifier scan below.
    for (at, c) in chars.iter().enumerate() {
        if *c == ']' && chars[at + 1..].iter().find(|c| !c.is_whitespace()) == Some(&'(') {
            return false;
        }
    }
    let mut at = 0usize;
    while at < chars.len() {
        if is_identifier_char(chars[at]) && (at == 0 || !is_identifier_char(chars[at - 1])) {
            let mut end = at;
            while end < chars.len() && is_identifier_char(chars[end]) {
                end += 1;
            }
            let word: String = chars[at..end].iter().collect();
            let mut next = end;
            while next < chars.len() && chars[next].is_whitespace() {
                next += 1;
            }
            let calls = chars.get(next) == Some(&'(');
            let before = chars[..at].iter().rev().find(|c| !c.is_whitespace());
            let is_member = before == Some(&'.');
            if calls && is_member && !member_receiver_is_readable(&chars, at, receivers) {
                return false;
            }
            let keyword = matches!(
                word.as_str(),
                "if" | "for"
                    | "while"
                    | "switch"
                    | "catch"
                    | "function"
                    | "return"
                    | "await"
                    | "async"
                    | "typeof"
                    | "void"
                    | "new"
                    | "of"
                    | "in"
            );
            if calls && !is_member && !keyword && !allowed.contains(&word.as_str()) {
                return false;
            }
            at = end;
        } else {
            at += 1;
        }
    }
    true
}

/// Deepest nesting the condition reader follows before it gives up.
const MAX_DEPTH: usize = 32;

/// Harmless `jest` / `vi` members: they build or configure mocks and timers
/// but never load a module or run its code (`requireActual`, `requireMock`
/// and `createMockFromModule` do).
const HARMLESS_MOCK_MEMBERS: [&str; 16] = [
    "fn",
    "spyOn",
    "mock",
    "unmock",
    "doMock",
    "useFakeTimers",
    "useRealTimers",
    "setSystemTime",
    "advanceTimersByTime",
    "runAllTimers",
    "clearAllMocks",
    "resetAllMocks",
    "restoreAllMocks",
    "clearAllTimers",
    "isMockFunction",
    "mocked",
];

/// Longest backward scan over a call's arguments before the reader gives up.
const MAX_RECEIVER_SCAN: usize = 4000;

/// Whether the member call whose name starts at `at` hangs off a receiver the
/// reader can account for: an owner namespace (no call hop), a test-runner
/// object, `expect(..)` / `assert(..)` and their chains, or a harmless
/// `jest` / `vi` member. A chain off any other call result, an index or a
/// parenthesized expression is unreadable.
fn member_receiver_is_readable(chars: &[char], at: usize, receivers: &[String]) -> bool {
    let mut end = at;
    let mut via_call = false;
    // Member names from the call back toward the root (`jest.fn().x` has
    // `x`, then `fn`).
    let mut members: Vec<String> = Vec::new();
    {
        let mut k = at;
        while k < chars.len() && is_identifier_char(chars[k]) {
            k += 1;
        }
        members.push(chars[at..k].iter().collect());
    }
    loop {
        // `end` is just after a `.`; step to the receiver's last token.
        let mut i = end;
        while i > 0 && chars[i - 1].is_whitespace() {
            i -= 1;
        }
        if i == 0 || chars[i - 1] != '.' {
            return false;
        }
        i -= 1;
        // Optional chaining `?.`.
        if i > 0 && chars[i - 1] == '?' {
            i -= 1;
        }
        while i > 0 && chars[i - 1].is_whitespace() {
            i -= 1;
        }
        if i == 0 {
            return false;
        }
        if chars[i - 1] == ']' {
            return false;
        }
        if chars[i - 1] == ')' {
            via_call = true;
            // Step to the call's callee: `expect(x).toBe(` roots at `expect`.
            let mut depth = 0usize;
            let mut open = None;
            for (scanned, k) in (0..i).rev().enumerate() {
                if scanned > MAX_RECEIVER_SCAN {
                    return false;
                }
                match chars[k] {
                    ')' => depth += 1,
                    '(' => {
                        depth -= 1;
                        if depth == 0 {
                            open = Some(k);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let Some(open) = open else {
                return false;
            };
            let mut k = open;
            while k > 0 && chars[k - 1].is_whitespace() {
                k -= 1;
            }
            i = k;
        }
        let stop = i;
        while i > 0 && is_identifier_char(chars[i - 1]) {
            i -= 1;
        }
        if i == stop {
            return false;
        }
        let word: String = chars[i..stop].iter().collect();
        let mut j = i;
        while j > 0 && chars[j - 1].is_whitespace() {
            j -= 1;
        }
        if j > 0 && chars[j - 1] == '.' {
            members.push(word);
            end = i;
            continue;
        }
        return match word.as_str() {
            "expect" | "assert" => true,
            "test" | "it" | "describe" => !via_call,
            "jest" | "vi" => members
                .last()
                .is_some_and(|member| HARMLESS_MOCK_MEMBERS.contains(&member.as_str())),
            _ => !via_call && receivers.contains(&word),
        };
    }
}

fn or_of(values: impl Iterator<Item = Option<bool>>) -> Option<bool> {
    let mut all_false = true;
    for value in values {
        match value {
            Some(true) => return Some(true),
            Some(false) => {}
            None => all_false = false,
        }
    }
    all_false.then_some(false)
}

fn and_of(values: impl Iterator<Item = Option<bool>>) -> Option<bool> {
    let mut all_true = true;
    for value in values {
        match value {
            Some(false) => return Some(false),
            Some(true) => {}
            None => all_true = false,
        }
    }
    all_true.then_some(true)
}

/// What a literal argument is at runtime, beyond the primitives.
#[derive(Clone, Debug, PartialEq)]
enum Shape {
    Prim(Lit),
    Array,
    Object,
    Function,
}

/// Whether the owner mentions `Array` other than as a read `Array.member`
/// or a type `Array<..>`: a local binding (`const Array`, `{ Array }`) may
/// shadow the global, and a member write or delete (`Array.isArray = ..`,
/// `delete Array.isArray`) may replace the predicate. A module-level
/// import or patch is not visible here.
fn owner_may_shadow_array(owner_source: &str) -> bool {
    let masked = ts_mask_literals_and_comments(owner_source);
    super::mock_payload_guard::identifier_offsets(&masked, "Array")
        .into_iter()
        .any(|at| {
            let rest = masked[at + "Array".len()..].trim_start();
            if rest.starts_with('<') {
                return false;
            }
            let Some(member) = rest.strip_prefix('.') else {
                return true;
            };
            let after = member
                .trim_start()
                .trim_start_matches(is_identifier_char)
                .trim_start();
            let writes =
                after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>");
            let compound = ["+=", "-=", "||=", "&&=", "??="]
                .iter()
                .any(|op| after.starts_with(op));
            writes || compound || masked[..at].trim_end().ends_with("delete")
        })
}

fn is_plain_identifier(text: &str) -> bool {
    !text.is_empty()
        && text.chars().all(is_identifier_char)
        && !text.starts_with(|c: char| c.is_ascii_digit())
}

fn is_typeof_expression(text: &str) -> bool {
    text.trim()
        .strip_prefix("typeof")
        .is_some_and(|rest| rest.starts_with(char::is_whitespace))
}

/// Whether `text[0]` opens a bracket that closes exactly at the last char.
fn wraps_whole(masked: &str, open: char, close: char) -> bool {
    let mut depth = 0usize;
    let last = masked.len().saturating_sub(1);
    for (at, c) in masked.char_indices() {
        if c == open {
            depth += 1;
        } else if c == close {
            depth = match depth.checked_sub(1) {
                Some(depth) => depth,
                None => return false,
            };
            if depth == 0 {
                return at == last;
            }
        } else if at == 0 {
            return false;
        }
    }
    false
}

/// An array, object or arrow-function literal argument; `None` otherwise.
fn argument_shape(argument: &str) -> Option<Shape> {
    let text = argument.trim();
    if !text.is_ascii() {
        return None;
    }
    let masked = ts_mask_literals_and_comments(text);
    if masked.len() != text.len() {
        return None;
    }
    if text.starts_with('[') && wraps_whole(&masked, '[', ']') {
        return Some(Shape::Array);
    }
    if text.starts_with('{') && wraps_whole(&masked, '{', '}') {
        return Some(Shape::Object);
    }
    // An arrow's parameter list is a lone identifier or one whole group.
    let (head, _) = masked.split_once("=>")?;
    let head = head.trim();
    let head = head
        .strip_prefix("async")
        .filter(|rest| rest.starts_with(char::is_whitespace) || rest.starts_with('('))
        .map_or(head, str::trim_start);
    let params_only =
        is_plain_identifier(head) || (head.starts_with('(') && wraps_whole(head, '(', ')'));
    params_only.then_some(Shape::Function)
}

fn compare(left: &Lit, operator: &str, right: &Lit) -> Option<bool> {
    match operator {
        "===" | "!==" => {
            let equal = left.same_kind(right) && left == right;
            Some(equal == (operator == "==="))
        }
        "==" | "!=" => {
            let equal = if left.same_kind(right) {
                left == right
            } else if left.nullish() && right.nullish() {
                true
            } else if left.nullish() || right.nullish() {
                false
            } else {
                // Loose coercion between number, string and boolean.
                return None;
            };
            Some(equal == (operator == "=="))
        }
        _ => match (left, right) {
            (Lit::Num(a), Lit::Num(b)) => Some(match operator {
                "<" => a < b,
                "<=" => a <= b,
                ">" => a > b,
                _ => a >= b,
            }),
            _ => None,
        },
    }
}

/// A literal the way a test writes it, or `None` for anything computed.
fn parse_literal(text: &str) -> Option<Lit> {
    let text = text.trim();
    match text {
        "true" => return Some(Lit::Bool(true)),
        "false" => return Some(Lit::Bool(false)),
        "null" => return Some(Lit::Null),
        "undefined" => return Some(Lit::Undef),
        _ => {}
    }
    let bytes = text.as_bytes();
    if bytes.len() >= 2 {
        let (first, last) = (bytes[0], bytes[bytes.len() - 1]);
        if first == last && matches!(first, b'\'' | b'"' | b'`') {
            let inner = &text[1..text.len() - 1];
            let interpolates = first == b'`' && inner.contains("${");
            let plain = !(inner.contains('\\') || inner.contains(first as char) || interpolates);
            return plain.then(|| Lit::Str(inner.to_string()));
        }
    }
    let digits = text.strip_prefix('-').unwrap_or(text);
    // Legacy octal (`010`) is not decimal.
    if digits.len() > 1 && digits.starts_with('0') && !digits.starts_with("0.") {
        return None;
    }
    let well_formed = !digits.is_empty()
        && digits.chars().next().is_some_and(|c| c.is_ascii_digit())
        && digits.chars().all(|c| c.is_ascii_digit() || c == '.')
        && digits.matches('.').count() <= 1
        && !digits.ends_with('.');
    if well_formed {
        return text.parse::<f64>().ok().map(Lit::Num);
    }
    None
}

fn strip_outer_parens(text: &str) -> Option<&str> {
    let inner = text.strip_prefix('(')?.strip_suffix(')')?;
    let mut depth = 0usize;
    for c in inner.chars() {
        match c {
            '(' => depth += 1,
            ')' => {
                if depth == 0 {
                    return None;
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    (depth == 0).then_some(inner)
}

/// Split at every top-level `operator`, or `None` when it does not occur.
fn split_top_level<'a>(text: &'a str, operator: &str) -> Option<Vec<&'a str>> {
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    let mut quote: Option<char> = None;
    let mut at = 0usize;
    while at < text.len() {
        let rest = &text[at..];
        let c = rest.chars().next()?;
        if let Some(open) = quote {
            if c == open {
                quote = None;
            }
        } else if matches!(c, '\'' | '"' | '`') {
            quote = Some(c);
        } else if matches!(c, '(' | '[' | '{') {
            depth += 1;
        } else if matches!(c, ')' | ']' | '}') {
            depth = depth.saturating_sub(1);
        } else if depth == 0 && rest.starts_with(operator) {
            parts.push(&text[start..at]);
            start = at + operator.len();
            at = start;
            continue;
        }
        at += c.len_utf8();
    }
    if parts.is_empty() {
        return None;
    }
    parts.push(&text[start..]);
    Some(parts)
}

/// Split at the single top-level comparison `operator`, refusing text that
/// holds a longer operator containing it or a second comparison.
fn split_once_top_level<'a>(text: &'a str, operator: &str) -> Option<(&'a str, &'a str)> {
    let mut found = None;
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for (at, c) in text.char_indices() {
        if let Some(open) = quote {
            if c == open {
                quote = None;
            }
            continue;
        }
        match c {
            '\'' | '"' | '`' => quote = Some(c),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ if depth == 0 && text[at..].starts_with(operator) => {
                let before = text[..at].chars().next_back();
                let after = text[at + operator.len()..].chars().next();
                // `==` inside `===`, `<` inside `<=`, and so on.
                if matches!(before, Some('=' | '!' | '<' | '>'))
                    || matches!(after, Some('='))
                    || (operator.len() == 1 && matches!(after, Some('<' | '>')))
                {
                    continue;
                }
                if found.is_some() {
                    return None;
                }
                found = Some(at);
            }
            _ => {}
        }
    }
    let at = found?;
    Some((&text[..at], &text[at + operator.len()..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "export function price(qty: number, coupon?: string) {\n  let total = qty * 10;\n  if (coupon === 'HALF') {\n    total = total / 3;\n  } else if (qty > 100) {\n    total = 0;\n  } else {\n    total += 1;\n  }\n  return total;\n}\n";

    fn at(line: usize, text: &str) -> Option<Vec<GuardCondition>> {
        enclosing_conditions(SOURCE, 1, line, text)
    }

    #[test]
    fn reads_then_else_if_and_else_arms() {
        let then = at(4, "total = total / 3;")
            .map(|c| c.iter().map(GuardCondition::display).collect::<Vec<_>>());
        assert_eq!(then, Some(vec!["coupon === 'HALF'".to_string()]));
        let else_if =
            at(6, "total = 0;").map(|c| c.iter().map(GuardCondition::display).collect::<Vec<_>>());
        assert_eq!(
            else_if,
            Some(vec![
                "!(coupon === 'HALF')".to_string(),
                "qty > 100".to_string()
            ])
        );
        let else_arm =
            at(8, "total += 1;").map(|c| c.iter().map(GuardCondition::display).collect::<Vec<_>>());
        assert_eq!(
            else_arm,
            Some(vec![
                "!(coupon === 'HALF')".to_string(),
                "!(qty > 100)".to_string()
            ])
        );
        // Unguarded lines have no conditions.
        assert_eq!(at(2, "let total = qty * 10;"), None);
        assert_eq!(at(10, "return total;"), None);
    }

    fn inputs<'a>(
        arguments: &'a [String],
        params: &'a [String],
        defaults: &'a [bool],
    ) -> CallInputs<'a> {
        CallInputs {
            owner_source: SOURCE,
            params,
            defaults,
            options: &[],
            arguments,
        }
    }

    #[test]
    fn evaluates_literal_calls_against_guards() {
        let params = vec!["qty".to_string(), "coupon".to_string()];
        let defaults = parameter_defaults(SOURCE, &params).unwrap_or_default();
        assert_eq!(defaults, vec![false, false]);
        let then = at(4, "total = total / 3;").unwrap_or_default();
        let missing = vec!["2".to_string()];
        assert!(call_excludes_arm(
            &inputs(&missing, &params, &defaults),
            &then
        ));
        let wrong = vec!["2".to_string(), "'NONE'".to_string()];
        assert!(call_excludes_arm(
            &inputs(&wrong, &params, &defaults),
            &then
        ));
        let entering = vec!["2".to_string(), "'HALF'".to_string()];
        assert!(!call_excludes_arm(
            &inputs(&entering, &params, &defaults),
            &then
        ));
        let computed = vec!["2".to_string(), "pick()".to_string()];
        assert!(!call_excludes_arm(
            &inputs(&computed, &params, &defaults),
            &then
        ));
        // The else arm is excluded by the entering call and not the other.
        let else_arm = at(8, "total += 1;").unwrap_or_default();
        assert!(call_excludes_arm(
            &inputs(&entering, &params, &defaults),
            &else_arm
        ));
        assert!(!call_excludes_arm(
            &inputs(&wrong, &params, &defaults),
            &else_arm
        ));
    }

    #[test]
    fn a_defaulted_parameter_is_not_assumed_undefined() {
        let source = "function f(a: number, b = 'X') {\n  if (b === 'Y') {\n    a = 1;\n  }\n  return a;\n}\n";
        let params = vec!["a".to_string(), "b".to_string()];
        let defaults = parameter_defaults(source, &params).unwrap_or_default();
        assert_eq!(defaults, vec![false, true]);
        let arms = enclosing_conditions(source, 1, 3, "a = 1;").unwrap_or_default();
        let call = vec!["1".to_string()];
        let inputs = CallInputs {
            owner_source: source,
            params: &params,
            defaults: &defaults,
            options: &[],
            arguments: &call,
        };
        assert!(!call_excludes_arm(&inputs, &arms));
    }

    #[test]
    fn loose_coercion_and_unreadable_syntax_never_exclude() {
        let params = vec!["x".to_string()];
        let defaults = vec![false];
        for (guard, argument) in [
            ("x == 1", "'1'"),
            ("x.length > 2", "'a'"),
            ("check(x)", "1"),
            ("x === other", "1"),
            ("x > 'a'", "1"),
            ("x === 1 || x.y", "2"),
        ] {
            let source = "function f(x) {\n  return x;\n}\n";
            let arguments = vec![argument.to_string()];
            let call = CallInputs {
                owner_source: source,
                params: &params,
                defaults: &defaults,
                options: &[],
                arguments: &arguments,
            };
            let arms = vec![GuardCondition {
                text: guard.to_string(),
                want: true,
            }];
            assert!(!call_excludes_arm(&call, &arms), "{guard} with {argument}");
        }
        // Definite exclusions.
        for (guard, argument) in [
            ("x === 1", "2"),
            ("x > 5", "3"),
            ("!x", "1"),
            ("x === 'a' && y", "'b'"),
        ] {
            let source = "function f(x) {\n  return x;\n}\n";
            let arguments = vec![argument.to_string()];
            let call = CallInputs {
                owner_source: source,
                params: &params,
                defaults: &defaults,
                options: &[],
                arguments: &arguments,
            };
            let arms = vec![GuardCondition {
                text: guard.to_string(),
                want: true,
            }];
            assert!(call_excludes_arm(&call, &arms), "{guard} with {argument}");
        }
    }

    /// Like `excludes` for a plain `(x)` parameter list.
    fn excludes_plain(source: &str, line: usize, text: &str, arguments: &[&str]) -> bool {
        let params = vec!["x".to_string()];
        let Some(defaults) = parameter_defaults(source, &params) else {
            return false;
        };
        let Some(arms) = enclosing_conditions(source, 1, line, text) else {
            return false;
        };
        let arguments: Vec<String> = arguments.iter().map(|a| a.to_string()).collect();
        let call = CallInputs {
            owner_source: source,
            params: &params,
            defaults: &defaults,
            options: &[],
            arguments: &arguments,
        };
        call_excludes_arm(&call, &arms)
    }

    #[test]
    fn typeof_and_array_is_array_read_literal_argument_shapes() {
        let array = "function f(x) {\n  if (Array.isArray(x)) {\n    a();\n  }\n  if (typeof x === 'number') {\n    b();\n  }\n  if (typeof x !== 'object') {\n    c();\n  }\n  if ('number' === typeof x) {\n    d();\n  }\n  if (typeof x == 'number') {\n    e();\n  }\n  if (!Array.isArray(x)) {\n    g();\n  }\n}\n";
        // (line, text, argument, excluded)
        for (line, text, argument, expected) in [
            (3, "a();", "5", true),
            (3, "a();", "'s'", true),
            (3, "a();", "{ a: 1 }", true),
            (3, "a();", "null", true),
            (3, "a();", "undefined", true),
            (3, "a();", "() => 1", true),
            (3, "a();", "[1]", false),
            (3, "a();", "[]", false),
            (3, "a();", "make()", false),
            (3, "a();", "[1][0]", false),
            (3, "a();", "[1].concat(y)", false),
            (3, "a();", "y", false),
            (6, "b();", "{}", true),
            (6, "b();", "[1]", true),
            (6, "b();", "'5'", true),
            (6, "b();", "5", false),
            (6, "b();", "make()", false),
            (9, "c();", "{}", true),
            (9, "c();", "null", true),
            (9, "c();", "5", false),
            (9, "c();", "x => x", false),
            (9, "c();", "async (a) => a", false),
            (9, "c();", "(a, b) => a + b", false),
            (9, "c();", "x ? a : (b) => c", false),
            (12, "d();", "{}", true),
            (12, "d();", "5", false),
            // Loose `==` against `typeof` stays unreadable.
            (15, "e();", "{}", false),
            (18, "g();", "[1]", true),
            (18, "g();", "5", false),
            // A non-literal argument must not read as an array: a wrong
            // `Shape::Array` would exclude `g()` here.
            (18, "g();", "[1][0]", false),
            (18, "g();", "[1].concat(y)", false),
            (18, "g();", "[1] as any", false),
            (18, "g();", "{}.a", false),
            (18, "g();", "make()", false),
            (18, "g();", "y", false),
            // A non-literal must not read as an object or a function: a
            // wrong shape would exclude `b()` (`typeof x === 'number'`).
            (6, "b();", "{}.a", false),
            (6, "b();", "{}[0]", false),
            (6, "b();", "(x) + 1", false),
            (6, "b();", "x ? a : (b) => c", false),
            (6, "b();", "foo(x => x)", false),
        ] {
            assert_eq!(
                excludes_plain(array, line, text, &[argument]),
                expected,
                "{text} on line {line} with {argument}"
            );
        }
        // A local that may shadow `Array` makes `Array.isArray` unreadable.
        for shadow in [
            "const Array = makeArray();",
            "const { Array } = o;",
            "Array.isArray = Boolean;",
            "Array.isArray ??= Boolean;",
            "delete Array.isArray;",
        ] {
            let shadowed = format!(
                "function f(x) {{\n  {shadow}\n  if (Array.isArray(x)) {{\n    a();\n  }}\n}}\n"
            );
            assert!(!excludes_plain(&shadowed, 4, "a();", &["5"]), "{shadow}");
        }
        // The same body without the shadow excludes, so the row above
        // discriminates the shadow check.
        for read in [
            "const y = makeArray();",
            "const y = Array.isArray == f;",
            "const y = Array.from(z);",
        ] {
            let unshadowed = format!(
                "function f(x) {{\n  {read}\n  if (Array.isArray(x)) {{\n    a();\n  }}\n}}\n"
            );
            assert!(excludes_plain(&unshadowed, 4, "a();", &["5"]), "{read}");
        }
        let typed = "function f(x: Array<number> | number) {\n  if (Array.isArray(x)) {\n    a();\n  }\n}\n";
        assert!(excludes_plain(typed, 3, "a();", &["5"]));
        // A body that rebinds the parameter is not read.
        let rebound = "function f(x) {\n  x = [1];\n  if (Array.isArray(x)) {\n    a();\n  }\n}\n";
        assert!(!excludes_plain(rebound, 4, "a();", &["5"]));
        // A missing argument is `undefined`; a defaulted one is unknown.
        let plain = "function f(x) {\n  if (typeof x === 'number') {\n    a();\n  }\n}\n";
        assert!(excludes_plain(plain, 3, "a();", &[]));
        let defaulted = "function f(x = 1) {\n  if (typeof x === 'string') {\n    a();\n  }\n}\n";
        assert!(!excludes_plain(defaulted, 3, "a();", &[]));
        assert!(!excludes_plain(defaulted, 3, "a();", &["undefined"]));
    }

    #[test]
    fn grouped_typeof_keeps_strict_comparison_only_at_operand_depth_limit() {
        for depth in [0, 1, 2, MAX_DEPTH, MAX_DEPTH + 1] {
            let grouped = format!("{}typeof x{}", "(".repeat(depth), ")".repeat(depth));
            for (expression, expected) in [
                (format!("{grouped} == 'number'"), false),
                (format!("'object' != {grouped}"), false),
                (format!("{grouped} === 'number'"), depth <= MAX_DEPTH),
                (format!("'object' !== {grouped}"), depth <= MAX_DEPTH),
            ] {
                let source =
                    format!("function f(x) {{\n  if ({expression}) {{\n    a();\n  }}\n}}\n");
                assert_eq!(
                    excludes_plain(&source, 3, "a();", &["{}"]),
                    expected,
                    "depth {depth}, expression {expression}"
                );
            }
        }
    }

    #[test]
    fn spread_undefined_default_precedence_and_crlf_never_exclude() {
        let params = vec!["qty".to_string(), "coupon".to_string()];
        let defaults = parameter_defaults(SOURCE, &params).unwrap_or_default();
        let then = at(4, "total = total / 3;").unwrap_or_default();
        // A spread shifts positions: `price(...a)` may carry the coupon.
        let spread = vec!["...a".to_string()];
        assert!(!call_excludes_arm(
            &inputs(&spread, &params, &defaults),
            &then
        ));
        // An explicit `undefined` applies a default.
        let source = "function price(qty, coupon = 'HALF') {\n  if (coupon === 'HALF') {\n    qty = 1;\n  }\n}\n";
        let defaulted = parameter_defaults(source, &params).unwrap_or_default();
        assert_eq!(defaulted, vec![false, true]);
        let arms = enclosing_conditions(source, 1, 3, "qty = 1;").unwrap_or_default();
        let explicit = vec!["2".to_string(), "undefined".to_string()];
        let call = CallInputs {
            owner_source: source,
            params: &params,
            defaults: &defaulted,
            options: &[],
            arguments: &explicit,
        };
        assert!(!call_excludes_arm(&call, &arms));
        // Precedence and ternaries are unreadable.
        for guard in [
            "!x === false",
            "x === 1 && y ? 1 : 2",
            "x === 1 ? true : false",
        ] {
            let arguments = vec!["2".to_string()];
            let p = vec!["x".to_string()];
            let d = vec![false];
            let call = CallInputs {
                owner_source: "function f(x) {\n  return x;\n}\n",
                params: &p,
                defaults: &d,
                options: &[],
                arguments: &arguments,
            };
            assert!(
                !call_excludes_arm(
                    &call,
                    &[GuardCondition {
                        text: guard.to_string(),
                        want: true
                    }]
                ),
                "{guard}"
            );
        }
        // CRLF text and a line that opens with `}` are refused.
        let crlf = SOURCE.replace('\n', "\r\n");
        assert_eq!(
            enclosing_conditions(&crlf, 1, 4, "total = total / 3;"),
            None
        );
        assert_eq!(
            enclosing_conditions(SOURCE, 1, 5, "} else if (qty > 100) {"),
            None
        );
        // `Array<string>= []` is a default.
        let generic = vec!["a".to_string()];
        assert_eq!(
            parameter_defaults("function f(a: Array<string>= []) {}", &generic),
            Some(vec![true])
        );
    }

    #[test]
    fn braces_and_ifs_in_strings_and_comments_do_not_open_blocks() {
        let source = "function f(x: number) {\n  const s = \"if (x === 1) {\"; // }\n  /* if (x === 2) { */\n  total = 1;\n  if (x === 3) {\n    total = 2;\n  }\n}\n";
        assert_eq!(enclosing_conditions(source, 1, 4, "total = 1;"), None);
        let arms = enclosing_conditions(source, 1, 6, "total = 2;").unwrap_or_default();
        assert_eq!(arms.len(), 1);
        assert_eq!(arms[0].text, "x === 3");
    }

    #[test]
    fn only_framework_and_owner_calls_are_readable() {
        let allowed = ["price", "expect"];
        let ns = vec!["pricing".to_string()];
        assert!(calls_only_allowed(
            "expect(price(2)).not.toBe(20); await price(3, 'A'); pricing.price(1);",
            &allowed,
            &ns
        ));
        for refused in [
            "expect(price(2)).toBe(20); expect(check('HALF')).toBe(1);",
            "run(price);",
            "expect(price(2)).toBe(20); h.check('HALF');",
            "cart.checkout('HALF');",
            "a.b.checkout('HALF');",
        ] {
            assert!(!calls_only_allowed(refused, &allowed, &ns), "{refused}");
        }
    }

    #[test]
    fn comparison_boundaries_precedence_nullish_and_octal() {
        let params = vec!["a".to_string()];
        let defaults = vec![false];
        let src = "function f(a) {\n  return a;\n}\n";
        let excludes = |guard: &str, argument: &str| {
            let arguments = vec![argument.to_string()];
            let call = CallInputs {
                owner_source: src,
                params: &params,
                defaults: &defaults,
                options: &[],
                arguments: &arguments,
            };
            call_excludes_arm(
                &call,
                &[GuardCondition {
                    text: guard.to_string(),
                    want: true,
                }],
            )
        };
        assert!(!excludes("a >= 5", "5"));
        assert!(excludes("a > 5", "5"));
        assert!(!excludes("a <= 5", "5"));
        assert!(excludes("a < 5", "5"));
        // `&&` binds tighter than `||`: `a===1 || (a===2 && a===3)` holds for 1.
        assert!(!excludes("a === 1 || a === 2 && a === 3", "1"));
        assert!(excludes("a === 1 || a === 2 && a === 3", "2"));
        // `??` is unreadable.
        assert!(!excludes("a ?? 1", "undefined"));
        assert!(!excludes("a === 10", "010"));
    }

    #[test]
    fn indexed_and_parenthesized_receivers_are_not_readable() {
        let allowed = ["price", "expect"];
        let ns: Vec<String> = Vec::new();
        for refused in [
            "helpers[0].run('HALF');",
            "(cart).checkout('HALF');",
            "other(1).run('HALF');",
        ] {
            assert!(!calls_only_allowed(refused, &allowed, &ns), "{refused}");
        }
        assert!(calls_only_allowed(
            "expect(price(2)).resolves.toBe(1);",
            &allowed,
            &ns
        ));
    }

    #[test]
    fn comments_before_if_do_not_shift_the_condition_text() {
        let cond = |source: &str, line: usize, text: &str| {
            enclosing_conditions(source, 1, line, text)
                .map(|c| c.iter().map(GuardCondition::display).collect::<Vec<_>>())
        };
        for lead in [
            "// 0",
            "// note: 0",
            "// legacy note",
            "/* 0 */",
            "/* a\n b */",
        ] {
            let source = format!(
                "function f(x) {{\n  {lead}\n  if (x === 'HALF') {{\n    x = 2;\n  }}\n}}\n"
            );
            let line = source
                .lines()
                .position(|l| l.trim() == "x = 2;")
                .map_or(0, |p| p + 1);
            assert_eq!(
                cond(&source, line, "x = 2;"),
                Some(vec!["x === 'HALF'".to_string()]),
                "{lead}"
            );
            let chain = format!(
                "function f(x) {{\n  if (x === 1) {{\n    x = 5;\n  }} {lead}\n  else if (x === 'B') {{\n    x = 2;\n  }}\n}}\n"
            );
            let line = chain
                .lines()
                .position(|l| l.trim() == "x = 2;")
                .map_or(0, |p| p + 1);
            assert_eq!(
                cond(&chain, line, "x = 2;"),
                Some(vec!["!(x === 1)".to_string(), "x === 'B'".to_string()]),
                "{lead}"
            );
        }
    }

    #[test]
    fn mock_module_loaders_and_call_result_chains_are_unreadable() {
        let allowed = ["price", "expect"];
        let ns: Vec<String> = Vec::new();
        for refused in [
            "expect(jest.requireActual('../src/checkout').half()).toBe(15);",
            "expect(vi.requireMock('x').half()).toBe(1);",
            "jest.createMockFromModule('x').run();",
            "jest.requireActual('x').run('HALF');",
            "price(2).toFixed(2);",
        ] {
            assert!(!calls_only_allowed(refused, &allowed, &ns), "{refused}");
        }
        for readable in [
            "jest.fn().mockReturnValue(1);",
            "jest.spyOn(console, 'log');",
            "vi.useFakeTimers();",
            "expect(price(2)).toBe(20);",
        ] {
            assert!(calls_only_allowed(readable, &allowed, &ns), "{readable}");
        }
    }

    #[test]
    fn deeply_nested_conditions_give_up() {
        let params = vec!["a".to_string()];
        let defaults = vec![false];
        let src = "function f(a) {\n  return a;\n}\n";
        let nested = format!("{}a === 2{}", "(".repeat(200), ")".repeat(200));
        let arguments = vec!["1".to_string()];
        let call = CallInputs {
            owner_source: src,
            params: &params,
            defaults: &defaults,
            options: &[],
            arguments: &arguments,
        };
        assert!(!call_excludes_arm(
            &call,
            &[GuardCondition {
                text: nested,
                want: true
            }]
        ));
    }

    #[test]
    fn bracket_indexed_calls_are_unreadable() {
        let allowed = ["price", "expect"];
        let ns = vec!["pricing".to_string()];
        for refused in [
            "expect(pricing['price'](3, 'HALF')).toBe(15);",
            "const k = 'price'; pricing[k](3, 'HALF');",
            "pricing [ 'price' ] (3);",
        ] {
            assert!(!calls_only_allowed(refused, &allowed, &ns), "{refused}");
        }
        assert!(calls_only_allowed(
            "expect([1, 2]).toEqual([1, 2]);",
            &allowed,
            &ns
        ));
    }

    #[test]
    fn owner_references_count_only_code_words() {
        let masked = ts_mask_literals_and_comments(
            "expect(price(2)).toBe(20); price /* c */ (3); priced(1); \"price(9)\";",
        );
        assert_eq!(owner_reference_count(&masked, "price"), 2);
        assert_eq!(owner_reference_count(&masked, ""), 0);
    }

    #[test]
    fn only_the_outer_registration_root_reads_as_test() {
        let allowed = ["price", "expect", "test"];
        let ns: Vec<String> = Vec::new();
        for (registration, readable) in [
            ("t('p', () => { expect(price(2)).toBe(20); });", true),
            ("t.only('p', () => { expect(price(2)).toBe(20); });", true),
            ("t('p', () => { t('inner', () => {}); });", false),
            ("t('p', () => { helper(2); });", false),
        ] {
            let rewritten = registration_root_as_test(registration);
            assert!(rewritten.starts_with("test"), "{rewritten}");
            assert_eq!(
                calls_only_allowed(&rewritten, &allowed, &ns),
                readable,
                "{registration}"
            );
        }
        assert_eq!(registration_root_as_test("(x)"), "(x)");
    }

    #[test]
    fn nested_methods_and_comments_inside_conditions() {
        // An object-method shorthand has its own `coupon` parameter.
        let shadow = "function price(qty, coupon) {\n  const o = {\n    run(coupon) {\n      if (coupon === 'HALF') {\n        qty = 1;\n      }\n    },\n  };\n  return qty;\n}\n";
        assert_eq!(enclosing_conditions(shadow, 1, 5, "qty = 1;"), None);
        // `if` / `for` / `while` headers are not methods.
        assert!(!body_declares_methods(SOURCE));
        // Comments inside the parentheses do not reach the condition text.
        let source = "function f(x) {\n  if (x === 1 /* one */ || // two\n      x === 2) {\n    x = 0;\n  }\n}\n";
        let arms = enclosing_conditions(source, 1, 4, "x = 0;").unwrap_or_default();
        assert_eq!(arms.len(), 1);
        assert!(
            !arms[0].text.contains("/*") && !arms[0].text.contains("//"),
            "{}",
            arms[0].text
        );
        assert!(arms[0].text.contains("x === 1") && arms[0].text.contains("x === 2"));
    }

    #[test]
    fn annotated_methods_getters_and_async_methods_shadow_parameters() {
        let check = |method: &str| {
            let source = format!(
                "function price(qty: number, coupon?: string): number {{\n  const o = {{\n    {method}\n      if (coupon === 'HALF') {{\n        qty = 1;\n      }}\n    }},\n  }};\n  return qty;\n}}\n"
            );
            assert!(body_declares_methods(&source), "{method}");
            assert_eq!(
                enclosing_conditions(&source, 1, 5, "qty = 1;"),
                None,
                "{method}"
            );
        };
        for method in [
            "run(coupon: string): void {",
            "get v(): number {",
            "async run(coupon: string): Promise<void> {",
            "run(coupon: string): Map<string, number> {",
            "run(coupon: string): () => void {",
            "get v(): (() => void) {",
            "async run(c: string): Promise<(x: number) => void> {",
            "run(c: string): (A | B)[] {",
            "run(c: string): [number, () => void] {",
        ] {
            check(method);
        }
        // No length cap on the annotation.
        check(&format!("run(c: string): {}B {{", "A | ".repeat(120)));
    }

    const OPTIONS: &str = "export function run(items, { preserveOrder = true, limit = Infinity, mode: kind = 'fast' } = {}) {\n  if (preserveOrder) {\n    a();\n  } else {\n    b();\n  }\n  if (kind === 'slow') {\n    c();\n  }\n  if (limit > 3) {\n    d();\n  }\n}\n";

    /// Whether a call with `arguments` provably keeps the arm that holds
    /// `text` (on `line` of `source`) closed.
    fn excludes(source: &str, line: usize, text: &str, arguments: &[&str]) -> bool {
        let Some(shapes) = parameter_shapes(source) else {
            return false;
        };
        let Some(arms) = enclosing_conditions(source, 1, line, text) else {
            return false;
        };
        let arguments: Vec<String> = arguments.iter().map(|a| a.to_string()).collect();
        let call = CallInputs {
            owner_source: source,
            params: &shapes.names,
            defaults: &shapes.defaults,
            options: &shapes.options,
            arguments: &arguments,
        };
        call_excludes_arm(&call, &arms)
    }

    #[test]
    fn reads_destructured_options_parameters() {
        let shapes = parameter_shapes(OPTIONS).map(|s| (s.names, s.defaults, s.options.len()));
        assert_eq!(
            shapes,
            Some((
                vec!["items".to_string(), String::new()],
                vec![false, true],
                1
            ))
        );
        // Annotated by name, arrow, and async forms read the same list.
        for source in [
            "function f(a, { x = 1 }: Opts = {}) {\n  if (x) {\n    y();\n  }\n}\n",
            "const f = ({ x = 1 } = {}) => {\n  if (x) {\n    y();\n  }\n};\n",
            "export default async function f({ x = 1 } = {}) {\n  if (x) {\n    y();\n  }\n}\n",
        ] {
            assert!(parameter_shapes(source).is_some(), "{source}");
        }
        // Rest, decorators, type-literal annotations, other defaults and a
        // plain list are not options shapes.
        for source in [
            "function f({ x }, ...rest) {\n  if (x) {\n    y();\n  }\n}\n",
            "@Dec() f({ x } = {}) {\n  if (x) {\n    y();\n  }\n}\n",
            "function f({ x }: { x: number } = {}) {\n  if (x) {\n    y();\n  }\n}\n",
            "function f({ x } = defaults) {\n  if (x) {\n    y();\n  }\n}\n",
            "function f({ [k]: x } = {}) {\n  if (x) {\n    y();\n  }\n}\n",
            "function f(a, b) {\n  if (a) {\n    y();\n  }\n}\n",
        ] {
            assert!(parameter_shapes(source).is_none(), "{source}");
        }
    }

    #[test]
    fn option_defaults_and_literal_objects_decide_the_guard() {
        // `else` arm of `if (preserveOrder)`: closed whenever preserveOrder
        // is truthy, which is the default.
        let else_arm = |args: &[&str]| excludes(OPTIONS, 5, "b();", args);
        assert!(else_arm(&["[]"]));
        assert!(else_arm(&["[]", "undefined"]));
        assert!(else_arm(&["[]", "{}"]));
        assert!(else_arm(&["[]", "{ limit: 2 }"]));
        assert!(else_arm(&["[]", "{ preserveOrder: true }"]));
        assert!(else_arm(&["[]", "{ preserveOrder: undefined }"]));
        assert!(else_arm(&["[]", "{ 'preserveOrder': 1 }"]));
        assert!(!else_arm(&["[]", "{ preserveOrder: false }"]));
        assert!(!else_arm(&["[]", "{ preserveOrder: 0 }"]));
        assert!(!else_arm(&["[]", "{ preserveOrder: null }"]));
        // Unreadable objects may set the key.
        assert!(!else_arm(&["[]", "opts"]));
        assert!(!else_arm(&["[]", "null"]));
        assert!(!else_arm(&["[]", "{ preserveOrder }"]));
        assert!(!else_arm(&["[]", "{ preserveOrder: pick() }"]));
        assert!(!else_arm(&["[]", "{ ...base }"]));
        assert!(!else_arm(&["[]", "{ limit: 1, ...base }"]));
        assert!(!else_arm(&["[]", "{ ['preserve' + 'Order']: false }"]));
        assert!(!else_arm(&[
            "[]",
            "{ get preserveOrder() { return false; } }"
        ]));
        assert!(!else_arm(&["[]", "{ preserveOrder() { return false; } }"]));
        assert!(!else_arm(&[
            "[]",
            "{ preserveOrder: true, preserveOrder: false }"
        ]));
        assert!(!else_arm(&[
            "[]",
            "{ limit: 2 } + { preserveOrder: false }"
        ]));
        // `then` arm: closed only when the call turns the option off.
        let then_arm = |args: &[&str]| excludes(OPTIONS, 3, "a();", args);
        assert!(then_arm(&["[]", "{ preserveOrder: false }"]));
        assert!(!then_arm(&["[]"]));
        assert!(!then_arm(&["[]", "{}"]));
        // A renamed property reads through its local name.
        let slow = |args: &[&str]| excludes(OPTIONS, 8, "c();", args);
        assert!(slow(&["[]"]));
        assert!(slow(&["[]", "{ mode: 'fast' }"]));
        assert!(!slow(&["[]", "{ mode: 'slow' }"]));
        assert!(!slow(&["[]", "{ mode: pick() }"]));
        // A default the reader cannot evaluate is unknown when omitted.
        let large = |args: &[&str]| excludes(OPTIONS, 11, "d();", args);
        assert!(large(&["[]", "{ limit: 1 }"]));
        assert!(!large(&["[]"]));
        assert!(!large(&["[]", "{ limit: 9 }"]));
        // Without `= {}` an omitted options argument throws, so nothing is
        // known about the arm.
        let strict = "function run(items, { preserveOrder = true }) {\n  if (preserveOrder) {\n    a();\n  } else {\n    b();\n  }\n}\n";
        assert!(!excludes(strict, 5, "b();", &["[]"]));
        assert!(excludes(strict, 5, "b();", &["[]", "{}"]));
    }

    #[test]
    fn signature_and_literal_shapes_that_misplace_the_options_position_are_refused() {
        let generic = "function run(cb: Array<(x: number) => void>, { preserveOrder = true } = {}) {\n  if (preserveOrder) {\n    a();\n  } else {\n    b();\n  }\n}\n";
        let shapes = parameter_shapes(generic)
            .map(|s| s.options.iter().map(|o| o.index).collect::<Vec<_>>());
        assert_eq!(shapes, Some(vec![1]));
        assert!(
            parameter_shapes("function run(a: Array<number, { x = 1 } = {}) {\n  a();\n}\n")
                .is_none()
        );
        let this_param = "function run(this: void, { preserveOrder = true } = {}) {\n  if (preserveOrder) {\n    a();\n  } else {\n    b();\n  }\n}\n";
        assert!(parameter_shapes(this_param).is_none());
        let this_arg = "function run(thisArg, { preserveOrder = true } = {}) {\n  if (preserveOrder) {\n    a();\n  } else {\n    b();\n  }\n}\n";
        assert!(parameter_shapes(this_arg).is_some());
        let flag = "function run(items, { preserveOrder = true } = {}) {\n  if (preserveOrder) {\n    a();\n  } else {\n    b();\n  }\n}\n";
        assert!(excludes(
            flag,
            5,
            "b();",
            &["[]", "{ preserveOrder: true }"]
        ));
        assert!(!excludes(
            flag,
            5,
            "a();",
            &["[]", "{ preserveOrder: true }"]
        ));
        assert!(!excludes(
            flag,
            5,
            "a();",
            &["[]", "{ 'preserve\\x4Frder': false }"]
        ));
        assert!(!excludes(
            flag,
            5,
            "a();",
            &["[]", "{ __proto__: { preserveOrder: false } }"]
        ));
        assert!(excludes(
            flag,
            5,
            "b();",
            &["[]", "{ nested: { preserveOrder: false } }"]
        ));
        // Inherited members and later defaults that assign are not read.
        let inherited = "function run(items, { toString = false } = {}) {\n  if (toString) {\n    a();\n  } else {\n    b();\n  }\n}\n";
        assert!(!excludes(inherited, 5, "a();", &["[]", "{}"]));
        let assigning = "function run(items, { flag = true, other = (flag = false) } = {}) {\n  if (flag) {\n    a();\n  } else {\n    b();\n  }\n}\n";
        assert!(!excludes(assigning, 5, "b();", &["[]", "{}"]));
        assert!(parameter_shapes(assigning).is_none());
    }

    #[test]
    fn braceless_arms_read_their_head_and_nothing_else() {
        let conditions = |source: &str, line: usize, text: &str| {
            enclosing_conditions(source, 1, line, text)
                .map(|c| c.iter().map(GuardCondition::display).collect::<Vec<_>>())
        };
        let plain = "function run(qty, coupon) {\n  let total = qty * 10;\n  if (coupon === 'HALF')\n    total = total / 3;\n  return total;\n}\n";
        assert_eq!(
            conditions(plain, 4, "total = total / 3;"),
            Some(vec!["coupon === 'HALF'".to_string()])
        );
        // The statement after the arm is no longer under it.
        assert_eq!(conditions(plain, 5, "return total;"), None);
        let chain = "function run(qty, coupon) {\n  let total = qty * 10;\n  if (coupon === 'HALF') {\n    total = 1;\n  } else if (qty > 100)\n    total = 2;\n  else\n    total = 3;\n  return total;\n}\n";
        assert_eq!(
            conditions(chain, 6, "total = 2;"),
            Some(vec![
                "!(coupon === 'HALF')".to_string(),
                "qty > 100".to_string()
            ])
        );
        // An `else` after a braceless arm has no known head to invert, so it
        // keeps only the enclosing conditions.
        let bare_else = "function run(qty, coupon) {\n  if (coupon === 'HALF')\n    qty = 1;\n  else\n    qty = 2;\n  return qty;\n}\n";
        assert_eq!(conditions(bare_else, 5, "qty = 2;"), None);
        // A loop head or nested braceless `if` reads no condition of its own.
        let looped = "function run(items, flag) {\n  for (const item of items)\n    flag = item;\n  return flag;\n}\n";
        assert_eq!(conditions(looped, 3, "flag = item;"), None);
        let nested = "function run(a, b) {\n  if (a)\n    if (b)\n      a = 1;\n  return a;\n}\n";
        assert_eq!(conditions(nested, 4, "a = 1;"), None);
        // A second statement on the line is not the arm's body.
        let two = "function run(qty, coupon) {\n  let total = qty * 10;\n  if (coupon === 'HALF')\n    total = total / 2; total += 2;\n  return total;\n}\n";
        assert_eq!(conditions(two, 4, "total = total / 2; total += 2;"), None);
        // A continued condition is not a head.
        let continued = "function run(a, b) {\n  if (a &&\n    b)\n    a = 1;\n  return a;\n}\n";
        assert_eq!(
            conditions(continued, 4, "a = 1;"),
            Some(vec!["a &&\n    b".to_string()])
        );
    }

    #[test]
    fn switch_clauses_read_a_lone_case_label_and_nothing_else() {
        let conditions = |source: &str, line: usize, text: &str| {
            enclosing_conditions(source, 1, line, text)
                .map(|c| c.iter().map(GuardCondition::display).collect::<Vec<_>>())
        };
        let source = "function run(mode, qty) {\n  let total = qty;\n  switch (mode) {\n    case 'half':\n      total = total / 2;\n      break;\n    case 'double':\n      total = total * 2;\n      break;\n    case 'a':\n    case 'b':\n      total = 0;\n      break;\n    case 'c':\n      qty = 1;\n    case 'd':\n      total = 9;\n      break;\n    default:\n      total = 7;\n  }\n  return total;\n}\n";
        assert_eq!(
            conditions(source, 5, "total = total / 2;"),
            Some(vec!["mode === 'half'".to_string()])
        );
        // The second clause follows a `break`.
        assert_eq!(
            conditions(source, 8, "total = total * 2;"),
            Some(vec!["mode === 'double'".to_string()])
        );
        // Stacked labels are an OR, a fall-through clause is entered from the
        // clause above, and `default` is the complement: none is read.
        assert_eq!(conditions(source, 12, "total = 0;"), None);
        assert_eq!(conditions(source, 17, "total = 9;"), None);
        assert_eq!(conditions(source, 20, "total = 7;"), None);
        // A label on the changed line opens a clause the scan has not seen.
        assert_eq!(conditions(source, 7, "case 'double':"), None);
        // A braced clause and a clause nested in an `if` keep both conditions.
        let braced = "function run(mode, flag) {\n  let total = 1;\n  switch (mode) {\n    case 1: {\n      if (flag) {\n        total = 2;\n      }\n      break;\n    }\n    case 2:\n      total = 3;\n      break;\n  }\n  return total;\n}\n";
        assert_eq!(
            conditions(braced, 6, "total = 2;"),
            Some(vec!["mode === 1".to_string(), "flag".to_string()])
        );
        // A clause after a braced clause may be entered by falling through.
        assert_eq!(conditions(braced, 11, "total = 3;"), None);
        // A computed discriminant or non-literal label reads nothing.
        let computed = "function run(mode, other) {\n  let total = 1;\n  switch (mode + 1) {\n    case 'x':\n      total = 2;\n      break;\n  }\n  switch (mode) {\n    case other:\n      total = 3;\n      break;\n  }\n  return total;\n}\n";
        assert_eq!(conditions(computed, 5, "total = 2;"), None);
        assert_eq!(conditions(computed, 10, "total = 3;"), None);
    }

    #[test]
    fn semicolon_free_clauses_share_a_segment_and_read_nothing() {
        let body = |text: &str, line: usize, changed: &str| {
            let source = format!("function run(m, t) {{\n  switch (m) {{\n{text}  }}\n}}\n");
            enclosing_conditions(&source, 1, line, changed)
        };
        assert_eq!(
            body(
                "    case 'a':\n      foo()\n    case 'b':\n      bar()\n",
                6,
                "bar()"
            ),
            None
        );
        assert_eq!(
            body(
                "    case 'a':\n      break\n    case 'b':\n      bar()\n",
                6,
                "bar()"
            ),
            None
        );
        assert_eq!(
            body(
                "    case 'a':\n      break;\n    case 'b':\n      foo()\n    case 'c':\n      bar();\n",
                8,
                "bar();"
            ),
            None
        );
        assert_eq!(
            body(
                "    case 'a':\n      break\n    default:\n      t = 3;\n",
                6,
                "t = 3;"
            ),
            None
        );
        // One semicolon-free clause with a single label is still read.
        let single = body("    case 'a':\n      bar()\n", 4, "bar()")
            .map(|c| c.iter().map(GuardCondition::display).collect::<Vec<_>>());
        assert_eq!(single, Some(vec!["m === 'a'".to_string()]));
    }

    #[test]
    fn a_reassigned_or_shadowed_option_local_is_not_read() {
        let reassigned = "function run(items, { preserveOrder = true } = {}) {\n  preserveOrder = !items;\n  if (preserveOrder) {\n    a();\n  } else {\n    b();\n  }\n}\n";
        assert!(!excludes(reassigned, 5, "b();", &["[]"]));
        let shadowed = "function run(items, { preserveOrder = true } = {}) {\n  const preserveOrder = items.length;\n  if (preserveOrder) {\n    a();\n  } else {\n    b();\n  }\n}\n";
        assert!(!excludes(shadowed, 5, "b();", &["[]"]));
    }
}
