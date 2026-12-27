//! A changed comparison joined to boolean parameters by `||` (#20206).
//!
//! In `if flag || price >= 100` the comparison decides the result only when
//! `flag` is false, so a boundary call that passes `flag = true` takes the
//! branch on either side of a `>` to `>=` edit. This reading only ever
//! withholds boundary credit, and only when it has read every call of the
//! owner in full: each one spells the guards as `true` or `false` and the
//! compared argument as a plain decimal number, at least one passes the
//! boundary value, and none of them holds every guard false while sitting on
//! the boundary. Anything it cannot read that way keeps the reading the
//! condition had without it. So does a suite whose tests lack the boundary
//! value: "add a boundary test" is then the right advice, whatever a comment
//! or production code passes.
//!
//! "Every call" means every call in the files the analysis indexed, and the
//! reading runs only on a complete workspace index. A file the workspace
//! walk leaves out (a configured exclusion, a generated marker, an ignored
//! directory such as `fixtures`, a symlink) is outside every reading, this
//! one included. A macro defined in another file that rewrites the arguments
//! of a call spelled inside its invocation is not seen either.

use super::super::rust_index::{FunctionSummary, RustIndex};
use crate::domain::Probe;

/// `flag` asks for the argument `true`; `!flag` asks for `false`.
type Guard = (String, bool);

struct Disjunction {
    guards: Vec<Guard>,
    left: String,
    operator: &'static str,
    right: String,
}

impl Disjunction {
    /// The compared parameter and the boundary literal.
    fn compared(&self, parameters: &[String]) -> Option<(&str, &str)> {
        let is_parameter = |operand: &str| parameters.iter().any(|name| name == operand);
        match (is_parameter(&self.left), is_parameter(&self.right)) {
            (true, false) => Some((&self.left, &self.right)),
            (false, true) => Some((&self.right, &self.left)),
            _ => None,
        }
    }
}

fn is_word(ch: char) -> bool {
    crate::analysis::is_name_letter(ch) || ch == '_'
}

fn is_identifier(text: &str) -> bool {
    text.chars()
        .next()
        .is_some_and(|ch| ch.is_alphabetic() || ch == '_')
        && text.chars().all(is_word)
}

/// A plain decimal integer (`100`, `10_000`), read as its value.
fn decimal(text: &str) -> Option<u128> {
    (text.starts_with(|ch: char| ch.is_ascii_digit())
        && text.chars().all(|ch| ch.is_ascii_digit() || ch == '_'))
    .then(|| text.replace('_', "").parse().ok())
    .flatten()
}

/// `a || !b || x > 100`: operands that are each a plain name, a negated
/// plain name, or the one ordering comparison between a name and a number.
fn parse(predicate: &str) -> Option<Disjunction> {
    let plain = predicate
        .chars()
        .all(|ch| is_word(ch) || matches!(ch, ' ' | '!' | '<' | '>' | '=' | '|'));
    if !plain {
        return None;
    }
    let mut guards = Vec::new();
    let mut comparison = None;
    for operand in predicate.split("||") {
        let operand = operand.trim();
        if operand.contains('|') {
            return None;
        }
        if let Some(operator) = [">=", "<=", ">", "<"]
            .into_iter()
            .find(|operator| operand.contains(operator))
        {
            let (left, right) = operand.split_once(operator)?;
            let (left, right) = (left.trim(), right.trim());
            let sides_are_plain = [left, right]
                .iter()
                .all(|side| is_identifier(side) || decimal(side).is_some());
            if !sides_are_plain || comparison.is_some() {
                return None;
            }
            comparison = Some((left.to_string(), operator, right.to_string()));
        } else {
            let (name, negated) = match operand.strip_prefix('!') {
                Some(name) => (name.trim(), true),
                None => (operand, false),
            };
            if !is_identifier(name) || matches!(name, "true" | "false") {
                return None;
            }
            guards.push((name.to_string(), negated));
        }
    }
    let (left, operator, right) = comparison?;
    (!guards.is_empty()).then_some(Disjunction {
        guards,
        left,
        operator,
        right,
    })
}

/// Why no call can tell the old comparison from the new one, when that is
/// what every call of the owner in the workspace shows. `None` leaves the
/// probe to the readings it had before this one.
pub(in crate::analysis) fn boundary_no_call_decides(
    probe: &Probe,
    owner: &FunctionSummary,
    index: &RustIndex,
    workspace_complete: bool,
) -> Option<String> {
    // "No call decides" is a claim about every call: a narrowed index
    // cannot make it.
    if !workspace_complete {
        return None;
    }
    let new = parse(probe.expression.trim())?;
    let old = parse(probe.before.as_deref()?.trim())?;
    // Only the operator moved, between the strict and the inclusive form of
    // one direction: the two versions then differ at the boundary value and
    // nowhere else.
    let flipped = matches!(
        (old.operator, new.operator),
        (">", ">=") | (">=", ">") | ("<", "<=") | ("<=", "<")
    );
    if !flipped || old.guards != new.guards || old.left != new.left || old.right != new.right {
        return None;
    }
    no_call_decides(&new, &probe.expression, probe.location.line, owner, index)
        .map(|(_, reason)| reason)
}

/// #20231: the same reading for a whole-repo predicate seam, which has no
/// old operator. `line_text` is the seam's source line and `comparison` its
/// expression; the answer is the guard list (`` `member = false` ``) when
/// every call of the owner is read in full and none holds the guards on the
/// boundary value.
///
/// Like the `check` reading, it stands in for a credited boundary row and
/// nothing else: `related_arguments(at)` gives the argument at position
/// `at` of each owner call in the seam's related tests, and unless one of
/// them is the boundary value the suite keeps its missing boundary value,
/// whatever a comment or production code passes.
pub(in crate::analysis) fn seam_boundary_no_call_decides(
    line_text: &str,
    comparison: &str,
    line: usize,
    owner: &FunctionSummary,
    index: &RustIndex,
    related_arguments: &dyn Fn(usize) -> Vec<String>,
) -> Option<String> {
    let predicate = line_text.trim().strip_prefix("if ")?.strip_suffix('{')?;
    let disjunction = parse(predicate.trim())?;
    let squash = |text: &str| text.split_whitespace().collect::<String>();
    let own = format!(
        "{}{}{}",
        disjunction.left, disjunction.operator, disjunction.right
    );
    if squash(comparison) != own {
        return None;
    }
    let parameters = super::activation::function_parameters(owner);
    let (compared, boundary) = disjunction.compared(&parameters)?;
    let boundary_value = decimal(boundary)?;
    let compared_at = parameters.iter().position(|name| name == compared)?;
    if !related_arguments(compared_at)
        .iter()
        .any(|argument| decimal(argument.trim()) == Some(boundary_value))
    {
        return None;
    }
    no_call_decides(&disjunction, predicate, line, owner, index).map(|(guards, _)| guards)
}

/// The guard list and the full reason when every call of `owner` is read in
/// full and none makes the comparison of `new` decide at its boundary.
fn no_call_decides(
    new: &Disjunction,
    expression: &str,
    line: usize,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> Option<(String, String)> {
    let parameters = super::activation::function_parameters(owner);
    let (compared, boundary) = new.compared(&parameters)?;
    let boundary_value = decimal(boundary)?;
    let largest = largest_value(owner, compared)?;
    if boundary_value > largest {
        return None;
    }
    let position = |name: &str| parameters.iter().position(|parameter| parameter == name);
    let compared_at = position(compared)?;
    let guards = new
        .guards
        .iter()
        .map(|(name, negated)| {
            (name != compared)
                .then(|| position(name))
                .flatten()
                .map(|at| (at, *negated))
        })
        .collect::<Option<Vec<_>>>()?;
    if !owner_reads_callers_values(expression, line, owner, index, new, compared) {
        return None;
    }
    let mut definitions = 0usize;
    let mut boundary_calls = 0usize;
    for (path, file) in index.files().iter() {
        let source: &str = &file.data().source;
        if reads_code_outside_the_index(path, source, index) {
            return None;
        }
        let mut defines_macros = None;
        for (start, _) in source.match_indices(owner.name.as_str()) {
            let after = &source[start + owner.name.len()..];
            if source[..start].chars().next_back().is_some_and(is_word)
                || after.chars().next().is_some_and(is_word)
            {
                continue;
            }
            // A macro defined beside a call may rewrite the call's tokens.
            if *defines_macros.get_or_insert_with(|| source.contains("macro_rules")) {
                return None;
            }
            if source[..start].trim_end().ends_with("fn")
                && source[..start].ends_with(char::is_whitespace)
            {
                definitions += 1;
                continue;
            }
            let after = after.trim_start();
            let Some(arguments) = after.strip_prefix('(') else {
                // A plain import is the one mention that is not a call;
                // a rename, a function value or a macro token may be.
                let line_start = source[..start].rfind('\n').map_or(0, |at| at + 1);
                let line = source[line_start..].lines().next().unwrap_or("").trim();
                if is_plain_import(line) && after.starts_with([';', ',', '}']) {
                    continue;
                }
                return None;
            };
            let arguments = &arguments[..arguments.find(')')?];
            // A nested call, a string, a comment or a tuple could hold a
            // comma or a bracket this split would misplace.
            if !arguments
                .chars()
                .all(|ch| is_word(ch) || ch.is_whitespace() || ch == ',')
            {
                return None;
            }
            let arguments: Vec<&str> = arguments.split(',').map(str::trim).collect();
            let arguments = match arguments.split_last() {
                Some((&"", rest)) => rest,
                _ => &arguments[..],
            };
            if arguments.len() != parameters.len() {
                return None;
            }
            // A literal past the parameter's type wraps under
            // `allow(overflowing_literals)`.
            let fed = decimal(arguments[compared_at]).filter(|fed| *fed <= largest)?;
            let at_boundary = fed == boundary_value;
            let mut decides = at_boundary;
            for (at, negated) in &guards {
                // An operand `flag` is false for `false`; `!flag` for `true`.
                let operand_false = match arguments[*at] {
                    "true" => *negated,
                    "false" => !*negated,
                    _ => return None,
                };
                decides &= operand_false;
            }
            if decides {
                return None;
            }
            boundary_calls += usize::from(at_boundary);
        }
    }
    if definitions != 1 || boundary_calls == 0 {
        return None;
    }
    let others = new
        .guards
        .iter()
        .map(|(name, negated)| format!("`{name} = {negated}`"))
        .collect::<Vec<_>>()
        .join(" and ");
    let reason = format!(
        "the changed boundary `{} {} {}` decides the result only when {others}, and no call of `{}` with {others} passes `{compared}` at the boundary value `{boundary}`, so ripr cannot tell whether a test reaches it",
        new.left, new.operator, new.right, owner.name
    );
    Some((others, reason))
}

/// One whole `use` statement on its line (`use app::{cut, other};`), with
/// no rename and nothing after it.
fn is_plain_import(line: &str) -> bool {
    let path = line.strip_prefix("pub ").unwrap_or(line);
    path.strip_prefix("use ")
        .and_then(|path| path.strip_suffix(';'))
        .is_some_and(|path| {
            path.chars()
                .all(|ch| is_word(ch) || matches!(ch, ':' | ',' | '{' | '}' | ' '))
                && !path
                    .split([':', ',', '{', '}', ' '])
                    .any(|word| word == "as")
        })
}

/// Whether `source` pulls in code the index may not hold: the word
/// `include` (the macro family, under any alias), a `path` attribute, or a
/// `mod` that is neither inline nor a `mod name;` whose file, looked up
/// beside the declaring file, is indexed (the workspace walk skips some
/// directories).
fn reads_code_outside_the_index(path: &std::path::Path, source: &str, index: &RustIndex) -> bool {
    let word_before = |at: usize| source[..at].chars().next_back().is_some_and(is_word);
    let includes = source
        .match_indices("include")
        .any(|(at, _)| !word_before(at));
    if includes || attribute_path(source) {
        return true;
    }
    let directory = path.parent().unwrap_or(std::path::Path::new(""));
    let own = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("");
    source.match_indices("mod").any(|(at, _)| {
        let rest = &source[at + 3..];
        if word_before(at) || rest.chars().next().is_some_and(is_word) {
            return false;
        }
        let rest = rest.trim_start();
        let name: &str = &rest[..rest.find(|ch: char| !is_word(ch)).unwrap_or(rest.len())];
        let after = rest[name.len()..].trim_start();
        if name.is_empty() || !is_identifier(name) {
            return true;
        }
        if after.starts_with('{') {
            return false;
        }
        if !after.starts_with(';') {
            return true;
        }
        ![
            directory.join(format!("{name}.rs")),
            directory.join(name).join("mod.rs"),
            directory.join(own).join(format!("{name}.rs")),
            directory.join(own).join(name).join("mod.rs"),
        ]
        .iter()
        .any(|candidate| index.files().get(candidate).is_some())
    })
}

/// The largest value every caller's literal for `parameter` must fit, from
/// the integer type the signature gives it.
fn largest_value(owner: &FunctionSummary, parameter: &str) -> Option<u128> {
    let signature = owner.body.split('{').next()?;
    let declared = signature.match_indices(parameter).find_map(|(at, _)| {
        let before_is_word = signature[..at].chars().next_back().is_some_and(is_word);
        let rest = signature[at + parameter.len()..].trim_start();
        (!before_is_word).then(|| rest.strip_prefix(':')).flatten()
    })?;
    let declared = declared.trim_start();
    let kind = &declared[..declared
        .find(|ch: char| !is_word(ch))
        .unwrap_or(declared.len())];
    match kind {
        "u8" => Some(u128::from(u8::MAX)),
        "i8" => Some(i8::MAX.unsigned_abs().into()),
        "u16" => Some(u128::from(u16::MAX)),
        "i16" => Some(i16::MAX.unsigned_abs().into()),
        "u32" | "i32" | "u64" | "i64" | "u128" | "i128" | "usize" | "isize" => {
            Some(i32::MAX.unsigned_abs().into())
        }
        _ => None,
    }
}

/// A `path` attribute, however it is spaced (`#[path = ..]`, `# [ path`,
/// `cfg_attr(.., path = ..)`).
fn attribute_path(source: &str) -> bool {
    source.match_indices("path").any(|(at, _)| {
        !source[..at].chars().next_back().is_some_and(is_word)
            && source[at + 4..].trim_start().starts_with('=')
    })
}

/// Whether the changed line is `if <the disjunction> {`, the owner's first
/// decision, in a function without `self` whose body does not mention the
/// condition's parameters before that line.
fn owner_reads_callers_values(
    expression: &str,
    line: usize,
    owner: &FunctionSummary,
    index: &RustIndex,
    disjunction: &Disjunction,
    compared: &str,
) -> bool {
    let Some(file) = index.files().get(&owner.file) else {
        return false;
    };
    let source: &str = &file.data().source;
    let squash = |text: &str| text.split_whitespace().collect::<String>();
    let opens_the_condition = source
        .lines()
        .nth(line.saturating_sub(1))
        .and_then(|text| text.trim().strip_prefix("if "))
        .and_then(|text| text.strip_suffix('{'))
        .is_some_and(|text| squash(text) == squash(expression));
    if !opens_the_condition || line <= owner.start_line {
        return false;
    }
    let head = source
        .lines()
        .skip(owner.start_line.saturating_sub(1))
        .take(line - owner.start_line)
        .collect::<Vec<_>>()
        .join("\n");
    let Some((signature, body)) = head.split_once('{') else {
        return false;
    };
    let mentions = |text: &str, name: &str| {
        text.match_indices(name).any(|(start, _)| {
            !text[..start].chars().next_back().is_some_and(is_word)
                && !text[start + name.len()..]
                    .chars()
                    .next()
                    .is_some_and(is_word)
        })
    };
    !mentions(signature, "self")
        && !mentions(signature, "mut")
        && disjunction
            .guards
            .iter()
            .map(|(name, _)| name.as_str())
            .chain([compared])
            .all(|name| !mentions(body, name))
        && super::activation::changed_line_is_first_decision(owner.start_line, source, line, false)
}
