//! A changed comparison joined to boolean parameters by `||` (#20206).
//!
//! In `if flag || price >= 100` the comparison decides the result only when
//! `flag` is false, so a boundary call that passes `flag = true` takes the
//! branch on either side of a `>` to `>=` edit. This reading only ever
//! withholds boundary credit, and only when it has read every call of the
//! owner in full: each one gives the guards as `true` or `false` and the
//! compared argument as a plain decimal number (in place, or through one
//! immutable `let` in the function holding the call), at least one passes the
//! boundary value, and none of them holds every guard false while sitting on
//! the boundary. Anything it cannot read that way keeps the reading the
//! condition had without it. So does a suite whose tests lack the boundary
//! value: "add a boundary test" is then the right advice, whatever a comment
//! or production code passes.
//!
//! An edit that also changes a guard (`!flag && price > 100` to
//! `flag && price >= 100`) is read by the same rule in
//! [`refine_changed_guard`], for operands joined by `||` or by `&&`: when the
//! whole old and new condition agree on every call, no call separates them.
//!
//! "Every call" means every call in the files the analysis indexed, and the
//! reading runs only on a complete workspace index. A file the workspace
//! walk leaves out (a configured exclusion, a generated marker, an ignored
//! directory such as `fixtures`, a symlink) is outside every reading, this
//! one included. A macro defined in another file that rewrites the arguments
//! of a call spelled inside its invocation, or that declares an item
//! shadowing a `let` or a parameter, is not seen either.

use super::super::rust_index::{FileFactsView, FunctionSummary, RustIndex};
use crate::domain::{Probe, ProbeFamily};

/// `flag` asks for the argument `true`; `!flag` asks for `false`.
type Guard = (String, bool);

/// How the operands of one condition are joined; a mix is not read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Joiner {
    Or,
    And,
}

#[derive(Clone)]
struct Condition {
    joiner: Joiner,
    guards: Vec<Guard>,
    left: String,
    operator: &'static str,
    right: String,
}

impl Condition {
    /// The compared parameter and the boundary literal.
    fn compared(&self, parameters: &[String]) -> Option<(&str, &str)> {
        let is_parameter = |operand: &str| parameters.iter().any(|name| name == operand);
        match (is_parameter(&self.left), is_parameter(&self.right)) {
            (true, false) => Some((&self.left, &self.right)),
            (false, true) => Some((&self.right, &self.left)),
            _ => None,
        }
    }

    /// The guards whose operands are all false, as a reason names them
    /// (`` `member = false` ``).
    fn false_guards(&self) -> String {
        self.guards
            .iter()
            .map(|(name, negated)| format!("`{name} = {negated}`"))
            .collect::<Vec<_>>()
            .join(" and ")
    }

    /// The condition's value for one call, whose arguments are `parameters`
    /// in order: each guard spelled `true` or `false`, the compared one a
    /// plain decimal number no larger than `largest`.
    fn holds(&self, parameters: &[String], arguments: &[&str], largest: u128) -> Option<bool> {
        let argument = |name: &str| {
            let at = parameters.iter().position(|parameter| parameter == name)?;
            arguments.get(at).copied()
        };
        let side = |operand: &str| match decimal(operand) {
            Some(value) => Some(value),
            None => decimal(argument(operand)?),
        };
        let (left, right) = (side(&self.left)?, side(&self.right)?);
        // A literal past the parameter's type wraps under
        // `allow(overflowing_literals)`.
        if left.max(right) > largest {
            return None;
        }
        let compared = match self.operator {
            ">" => left > right,
            ">=" => left >= right,
            "<" => left < right,
            _ => left <= right,
        };
        let guards = self
            .guards
            .iter()
            .map(|(name, negated)| match argument(name)? {
                "true" => Some(!*negated),
                "false" => Some(*negated),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?;
        let mut operands = guards.into_iter().chain([compared]);
        Some(match self.joiner {
            Joiner::Or => operands.any(|operand| operand),
            Joiner::And => operands.all(|operand| operand),
        })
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

/// `a || !b || x > 100`, or the same joined by `&&`: operands that are each
/// a plain name, a negated plain name, or the one ordering comparison between
/// a name and a number.
fn parse(predicate: &str) -> Option<Condition> {
    let plain = predicate
        .chars()
        .all(|ch| is_word(ch) || matches!(ch, ' ' | '!' | '<' | '>' | '=' | '|' | '&'));
    if !plain {
        return None;
    }
    let (joiner, joined_by) = if predicate.contains("&&") {
        (Joiner::And, "&&")
    } else {
        (Joiner::Or, "||")
    };
    let mut guards = Vec::new();
    let mut comparison = None;
    for operand in predicate.split(joined_by) {
        let operand = operand.trim();
        if operand.contains(['|', '&']) {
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
    (!guards.is_empty()).then_some(Condition {
        joiner,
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
    let new = parse(probe.expression.trim())?;
    let old = parse(probe.before.as_deref()?.trim())?;
    // Only the operator moved, between the strict and the inclusive form of
    // one direction: the two versions then differ at the boundary value and
    // nowhere else.
    let flipped = matches!(
        (old.operator, new.operator),
        (">", ">=") | (">=", ">") | ("<", "<=") | ("<=", "<")
    );
    if !flipped
        || old.joiner != Joiner::Or
        || new.joiner != Joiner::Or
        || old.guards != new.guards
        || old.left != new.left
        || old.right != new.right
        || !workspace_complete
        || !no_call_tells_apart(
            &old,
            &new,
            &probe.expression,
            probe.location.line,
            owner,
            index,
        )
    {
        return None;
    }
    let parameters = super::activation::function_parameters(owner);
    let (compared, boundary) = new.compared(&parameters)?;
    let others = new.false_guards();
    Some(format!(
        "the changed boundary `{} {} {}` decides the result only when {others}, and no call of `{}` with {others} passes `{compared}` at the boundary value `{boundary}`, so ripr cannot tell whether a test reaches it",
        new.left, new.operator, new.right, owner.name
    ))
}

/// #20231: the same reading for a whole-repo predicate seam, which has no
/// old operator: the condition is compared with itself under the other form
/// of its direction (`>` for `>=`). `line_text` is the seam's source line and
/// `comparison` its expression; the answer is the guard list
/// (`` `member = false` ``) when every call of the owner is read in full and
/// none holds the guards on the boundary value.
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
    let new = parse(predicate.trim())?;
    let squash = |text: &str| text.split_whitespace().collect::<String>();
    let own = format!("{}{}{}", new.left, new.operator, new.right);
    if new.joiner != Joiner::Or || squash(comparison) != own {
        return None;
    }
    let parameters = super::activation::function_parameters(owner);
    let (compared, boundary) = new.compared(&parameters)?;
    let boundary_value = decimal(boundary)?;
    let compared_at = parameters.iter().position(|name| name == compared)?;
    if !related_arguments(compared_at)
        .iter()
        .any(|argument| decimal(argument.trim()) == Some(boundary_value))
    {
        return None;
    }
    let old = Condition {
        operator: match new.operator {
            ">" => ">=",
            ">=" => ">",
            "<" => "<=",
            _ => "<",
        },
        ..new.clone()
    };
    no_call_tells_apart(&old, &new, predicate, line, owner, index).then(|| new.false_guards())
}

/// #20206: an edit that changes a guard beside the comparison
/// (`!flag && price > 100` to `flag && price >= 100`). A credited boundary
/// row reads the comparison alone, so it settles nothing when both whole
/// conditions give every call the same result. Such a row is dropped and the
/// boundary is unresolved; a value the tests lack, or a reason already
/// named, stands as it is.
///
/// The old condition is known only when the line is the owner's one change:
/// another edit in the owner may have moved the guard's meaning
/// (`let flag = !flag;`).
pub(in crate::analysis) fn refine_changed_guard(
    context: &super::ProbeContext<'_>,
    gathered: &mut super::activation::ActivationWithBoundaryInput,
) {
    if gathered.unresolved_boundary.is_some()
        || !gathered.activation.missing_discriminators.is_empty()
        || !super::activation::has_observed_boundary_equality(&gathered.activation)
    {
        return;
    }
    let Some(reason) = changed_guard_no_call_tells_apart(context) else {
        return;
    };
    gathered
        .activation
        .observed_values
        .retain(|fact| !fact.value.contains(" == "));
    gathered.unresolved_boundary = Some(reason);
}

fn changed_guard_no_call_tells_apart(context: &super::ProbeContext<'_>) -> Option<String> {
    let probe = context.probe;
    let owner = context.owner_fn?;
    let old_line = context.owner_sole_change.as_deref()?;
    if !matches!(probe.family, ProbeFamily::Predicate) {
        return None;
    }
    let old_text = old_line.trim().strip_prefix("if ")?.strip_suffix('{')?;
    let old = parse(old_text.trim())?;
    let new = parse(probe.expression.trim())?;
    if old.joiner != new.joiner
        || old.guards == new.guards
        || old.left != new.left
        || old.right != new.right
        || holds_other_names(&owner.body)
        || !context.workspace_complete
        || !no_call_tells_apart(
            &old,
            &new,
            &probe.expression,
            probe.location.line,
            owner,
            context.index,
        )
    {
        return None;
    }
    Some(format!(
        "every call of `{}` gives the changed condition `{}` the same result as `{}` had, so ripr cannot tell whether a test reaches an input that separates them",
        owner.name,
        probe.expression.trim(),
        old_text.trim()
    ))
}

/// Whether every indexed call of the owner is read in full, one of them
/// passes the boundary value, and `old` and `new` agree on each. "No call" is
/// a claim about every call, so the callers need a complete index.
fn no_call_tells_apart(
    old: &Condition,
    new: &Condition,
    expression: &str,
    line: usize,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    calls_agree(old, new, expression, line, owner, index)
        .is_some_and(|boundary_calls| boundary_calls > 0)
}

/// How many calls pass the boundary value, when every call is read and none
/// tells `old` from `new`.
fn calls_agree(
    old: &Condition,
    new: &Condition,
    expression: &str,
    line: usize,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> Option<usize> {
    let parameters = super::activation::function_parameters(owner);
    let (compared, boundary) = new.compared(&parameters)?;
    let boundary_value = decimal(boundary)?;
    let largest = largest_value(owner, compared)?;
    if boundary_value > largest {
        return None;
    }
    let position = |name: &str| parameters.iter().position(|parameter| parameter == name);
    let compared_at = position(compared)?;
    let guards = || {
        old.guards
            .iter()
            .chain(&new.guards)
            .map(|(name, _)| name.as_str())
    };
    if guards().any(|name| name == compared || position(name).is_none())
        || !owner_reads_callers_values(
            expression,
            line,
            owner,
            index,
            &guards().chain([compared]).collect::<Vec<_>>(),
        )
    {
        return None;
    }
    // An owner whose own names may shadow its parameters keeps the reading of
    // calls that spell their literals in place, and no other.
    let reads_lets = !holds_other_names(&owner.body);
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
            let bound = if reads_lets {
                let_bound_arguments(&file, source, start, arguments)
            } else {
                arguments.iter().map(|text| (*text).to_string()).collect()
            };
            let arguments: Vec<&str> = bound.iter().map(|argument| argument.trim()).collect();
            if old.holds(&parameters, &arguments, largest)?
                != new.holds(&parameters, &arguments, largest)?
            {
                return None;
            }
            boundary_calls += usize::from(decimal(arguments[compared_at]) == Some(boundary_value));
        }
    }
    (definitions == 1).then_some(boundary_calls)
}

/// The call's arguments, each plain name replaced by the literal its one
/// immutable `let` binds in the function holding the call (`let flag = true;
/// cut(100, flag)`). A name that is not read this way stays as it is, and the
/// call is then unread.
fn let_bound_arguments(
    file: &FileFactsView<'_>,
    source: &str,
    at: usize,
    arguments: &[&str],
) -> Vec<String> {
    let arguments: Vec<String> = arguments.iter().map(|text| (*text).to_string()).collect();
    let is_literal = |text: &str| matches!(text, "true" | "false") || decimal(text).is_some();
    if arguments.iter().all(|argument| is_literal(argument)) {
        return arguments;
    }
    let line = source[..at].matches('\n').count() + 1;
    let functions = file
        .functions
        .iter()
        .map(|function| (function.start_line, function.end_line, &function.body));
    let tests = file
        .tests
        .iter()
        .map(|test| (test.start_line, test.end_line, &test.body));
    // The line only narrows the choice: two functions can share it, so the
    // body must be found in the source around the call itself.
    let holds_the_call = |body: &str| {
        source
            .match_indices(body)
            .any(|(start, _)| (start..start + body.len()).contains(&at))
    };
    let Some(body) = functions
        .chain(tests)
        .filter(|(start, end, body)| (*start..=*end).contains(&line) && holds_the_call(body))
        .map(|(_, _, body)| body.as_str())
        .min_by_key(|body| body.len())
    else {
        return arguments;
    };
    if holds_other_names(body) {
        return arguments;
    }
    crate::analysis::test_grip_evidence::with_let_bound_values(body, arguments, &is_literal)
}

/// Whether a function's body spells the keyword of an item or an import. An
/// item has its own scope, and either can shadow a local or a parameter; a
/// glob import does so without spelling the name.
///
/// A character with another spelling counts too: Rust reads both spellings of
/// an accented letter as one name, and some of its blanks are not ASCII, so a
/// comparison of the text can miss a later `let` of the same name.
pub(in crate::analysis) fn holds_other_names(function: &str) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(function);
    let Some((_signature, body)) = masked.split_once('{') else {
        return true;
    };
    !body.chars().all(crate::analysis::folds_to_itself)
        || body.split(|ch: char| !is_word(ch)).any(|word| {
            matches!(
                word,
                "fn" | "mod" | "impl" | "trait" | "const" | "static" | "use"
            )
        })
}

/// Whether a function's body holds what the run of both versions does not read:
/// an item other than a constant, a function or an import, or code outside
/// ASCII ([`holds_other_names`]).
pub(in crate::analysis) fn holds_unread_items(function: &str) -> bool {
    let masked = crate::analysis::extract::mask_comments_and_strings(function);
    let Some((_signature, body)) = masked.split_once('{') else {
        return true;
    };
    !body.is_ascii()
        || body
            .split(|ch: char| !is_word(ch))
            .any(|word| matches!(word, "mod" | "impl" | "trait" | "static"))
}

/// Whether the workspace may call `owner` where the index does not show the
/// arguments: in a file that the index does not hold, or through a macro.
pub(in crate::analysis) fn calls_may_be_unseen(owner: &FunctionSummary, index: &RustIndex) -> bool {
    index.files().iter().any(|(path, file)| {
        let source: &str = &file.data().source;
        reads_code_outside_the_index(path, source, index)
            || (source.contains("macro_rules") && source.contains(owner.name.as_str()))
    })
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
pub(in crate::analysis) fn reads_code_outside_the_index(
    path: &std::path::Path,
    source: &str,
    index: &RustIndex,
) -> bool {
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

/// Whether the changed line is `if <the condition> {`, the owner's first
/// decision, in a function without `self` whose body does not mention the
/// condition's parameters (`names`) before that line.
fn owner_reads_callers_values(
    expression: &str,
    line: usize,
    owner: &FunctionSummary,
    index: &RustIndex,
    names: &[&str],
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
    // Rust reads two spellings of an accented letter as one name, so a `let`
    // before the condition can shadow a parameter this comparison misses.
    // The head is masked whole: a comment on the signature may hold a brace.
    crate::analysis::extract::mask_comments_and_strings(&head)
        .split_once('{')
        .is_some_and(|(_, code)| code.chars().all(crate::analysis::folds_to_itself))
        && !mentions(signature, "self")
        && !mentions(signature, "mut")
        && names.iter().all(|name| !mentions(body, name))
        && super::activation::changed_line_is_first_decision(owner.start_line, source, line, false)
}
