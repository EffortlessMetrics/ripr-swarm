//! A replaced method of an exported object literal (#17990).
//!
//! An owner such as `export const api = { rate(region) { return 20; } }` is
//! related on the owner name (`api.rate("eu")` is a call on `api`). When the
//! test replaces the member the changed line belongs to, the call runs the
//! replacement and the changed body never executes:
//!
//! ```ts
//! vi.spyOn(api, "rate").mockReturnValue(20);
//! sinon.stub(api, "rate").returns(20);
//! api.rate = () => 20;
//! ```
//!
//! `method_replacement_guard` reads the same replacements for class methods,
//! whose owner name is the member. Here the member has to be found first:
//! [`changed_object_member`] maps the changed line to the key of the object
//! literal member whose function body holds it, and [`withhold`] drops the
//! related tests whose body replaces that key on a local bound to the owner.
//! A spy that only calls through (`vi.spyOn(api, "rate")` with no fabricated
//! value) still runs the changed body and keeps its relation, as does a
//! replacement of another member or on another object.

use super::classifier::{balanced_close_offset, owner_source_lines};
use super::related_tests::{is_javascript_identifier_char, owner_spy_call_fabricated};
use super::tests_extract::second_argument_literal;
use super::*;

/// The related tests left after the gate, and the limitation naming the
/// first withheld one.
pub(crate) struct ObjectMemberGate<'a> {
    pub(crate) kept: Vec<TypeScriptRelatedCandidate<'a>>,
    pub(crate) limitation: TypeScriptNamedLimitation,
}

/// Drop the related tests that replace the object-literal member holding
/// `line`. `None` when the owner is not an object literal, the line is not
/// inside a function-valued member, or no related test replaces that member.
pub(crate) fn withhold<'a>(
    owner: &TypeScriptOwner,
    line: usize,
    candidates: &[TypeScriptRelatedCandidate<'a>],
    workspace_root: Option<&Path>,
) -> Option<ObjectMemberGate<'a>> {
    if candidates.is_empty() {
        return None;
    }
    let member = changed_object_member(owner, line, workspace_root)?;
    let first = candidates
        .iter()
        .find(|candidate| test_replaces_object_member(candidate.test, owner, &member))?;
    let limitation = TypeScriptNamedLimitation {
        name: "typescript_spy_fabricated_observer",
        sample_source: format!("{}:{}", normalized_path(&first.test.file), first.test.line),
        why_not_actionable: format!(
            "test `{}` replaces `{}.{}` (a spy with a fabricated value, a stub or a member assignment) before calling it; the observed value does not flow from the changed sink",
            first.test.name, owner.name, member
        ),
        repair_route: "analysis/typescript-spy-oracle-resolution",
    };
    Some(ObjectMemberGate {
        kept: candidates
            .iter()
            .filter(|candidate| !test_replaces_object_member(candidate.test, owner, &member))
            .copied()
            .collect(),
        limitation,
    })
}

/// The key of the object-literal member whose function body holds `line`,
/// when the owner's initializer is an object literal (`const api = { ... }`).
pub(crate) fn changed_object_member(
    owner: &TypeScriptOwner,
    line: usize,
    workspace_root: Option<&Path>,
) -> Option<String> {
    let first_line = if owner.source_text.is_some() {
        owner.source_start_line()
    } else {
        owner.start_line
    };
    let lines = owner_source_lines(owner, workspace_root)?;
    let index = line.checked_sub(first_line)?;
    if index >= lines.len() {
        return None;
    }
    let text = lines.join("\n");
    let line_start: usize = lines.iter().take(index).map(|text| text.len() + 1).sum();
    let line_end = line_start + lines.get(index)?.len();
    object_member_at(&text, line_start, line_end)
}

/// One top-level member of an object literal: its key when it is a plain
/// identifier, and the byte range from the key to the member's end.
struct Member {
    key: Option<String>,
    start: usize,
    end: usize,
}

/// The key of the function-valued member of the object literal `text`
/// declares whose range covers `start..end`. `None` when `text` does not
/// declare an object literal (`<name> = {`), or the range is not inside one
/// function-valued member with a plain identifier key.
fn object_member_at(text: &str, start: usize, end: usize) -> Option<String> {
    let open = text.find('{')?;
    // The literal must be the initializer itself: `= {`. A type annotation
    // holding braces (`const api: { rate(): number } = {`) is not read.
    if !text[..open].trim_end().ends_with('=') || text[..open].contains("=>") {
        return None;
    }
    let members = top_level_members(text, open)?;
    let member = members
        .iter()
        .find(|member| member.start <= start && end <= member.end)?;
    let key = member.key.as_deref()?;
    let rest = text.get(member.start + key.len()..member.end)?.trim_start();
    // `key(...) { ... }` or `key<T>(...) { ... }` is a method; `key: <fn>`
    // is a function-valued property.
    let function_valued = rest.starts_with('(')
        || rest.starts_with('<')
        || rest.strip_prefix(':').is_some_and(|value| {
            let value = value.trim_start();
            value.starts_with("function")
                || value.starts_with("async")
                || value
                    .find("=>")
                    .is_some_and(|arrow| !value[..arrow].contains('{'))
        });
    function_valued.then(|| key.to_string())
}

/// The top-level members of the object literal opening at `open`, split at
/// depth-one commas. Strings, template literals and comments are skipped.
/// `None` when the literal does not close.
fn top_level_members(text: &str, open: usize) -> Option<Vec<Member>> {
    let mut members = Vec::new();
    let mut depth = 0usize;
    let mut member_start = open + 1;
    let mut chars = text
        .char_indices()
        .skip_while(|(at, _)| *at < open)
        .peekable();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    while let Some((at, ch)) = chars.next() {
        if let Some(open_quote) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open_quote {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '/' if chars.peek().is_some_and(|(_, next)| *next == '/') => {
                for (_, skipped) in chars.by_ref() {
                    if skipped == '\n' {
                        break;
                    }
                }
            }
            '/' if chars.peek().is_some_and(|(_, next)| *next == '*') => {
                let mut previous = ' ';
                chars.next();
                for (_, skipped) in chars.by_ref() {
                    if previous == '*' && skipped == '/' {
                        break;
                    }
                    previous = skipped;
                }
            }
            '{' | '(' | '[' => depth += 1,
            '}' | ')' | ']' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    members.push(member(text, member_start, at));
                    return Some(members);
                }
            }
            ',' if depth == 1 => {
                members.push(member(text, member_start, at));
                member_start = at + 1;
            }
            _ => {}
        }
    }
    None
}

/// The member written in `text[start..end]`: its key is the leading plain
/// identifier, after an `async` or generator prefix. A getter, setter,
/// spread, computed or quoted key has no key here.
fn member(text: &str, start: usize, end: usize) -> Member {
    let raw = text.get(start..end).unwrap_or_default();
    let mut offset = start + (raw.len() - raw.trim_start().len());
    let mut rest = raw.trim_start();
    for prefix in ["async ", "*"] {
        if let Some(after) = rest.strip_prefix(prefix) {
            let trimmed = after.trim_start();
            offset += rest.len() - trimmed.len();
            rest = trimmed;
        }
    }
    let len: usize = rest
        .chars()
        .take_while(|ch| is_javascript_identifier_char(*ch))
        .map(char::len_utf8)
        .sum();
    let word = &rest[..len];
    let after = rest[len..].trim_start();
    // `get name() {}` / `set name(v) {}`: the accessor keyword is followed by
    // another identifier, not by `(`, `<` or `:`.
    let key = (len > 0
        && (after.starts_with('(') || after.starts_with('<') || after.starts_with(':')))
    .then(|| word.to_string());
    Member {
        key,
        start: offset,
        end,
    }
}

/// The names the test file binds to the owner object: a named or default
/// import of it, and `<namespace>.<owner>` for a namespace import.
fn owner_receivers(test: &TypeScriptTest, owner: &TypeScriptOwner) -> Vec<String> {
    test.imports_in_file
        .iter()
        .filter_map(|import| {
            if import.namespace {
                return Some(format!("{}.{}", import.local, owner.name));
            }
            match import.imported.as_deref() {
                Some(imported) if imported == owner.name => Some(import.local.clone()),
                Some("default") if owner.exported_as_default => Some(import.local.clone()),
                None if import.local == owner.name => Some(import.local.clone()),
                _ => None,
            }
        })
        .collect()
}

/// Words that put the real member back, or route a double to it. A body
/// holding one is left alone: where the restore sits relative to the asserted
/// call is not read.
const RESTORING_WORDS: [&str; 7] = [
    "mockRestore",
    "mockReset",
    "restoreAllMocks",
    "resetAllMocks",
    ".restore(",
    "callThrough",
    "wrappedMethod",
];

/// `true` when the test body replaces member `key` on a local bound to the
/// owner object: a `spyOn(<owner>, "key")` with a fabricated value, a
/// `stub(<owner>, "key")`, or an assignment to `<owner>.key`.
///
/// The replacement has to stand before the first `<owner>.key(...)` call, and
/// the body must not be able to reach the real member afterwards: a restore
/// or reset, a call-through, a read of `<owner>.key` that could capture the
/// real function, a destructuring or redeclaration of the owner name, or a
/// `*Once` value with more than one call all leave the test related.
pub(crate) fn test_replaces_object_member(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    key: &str,
) -> bool {
    if replaced_in_ubq_file(test, key) {
        return true;
    }
    let body = test.body_text.as_str();
    if RESTORING_WORDS.iter().any(|word| body.contains(word)) {
        return false;
    }
    let whole = test.body_text.as_str();
    owner_receivers(test, owner).iter().any(|receiver| {
        body_prefix_replaces_member(body, whole, receiver, key)
            || setup_hooks_effectively_replace_member(
                test.setup_hook_bodies
                    .iter()
                    .chain(&test.runner_setup_hook_bodies),
                body,
                receiver,
                key,
            )
    })
}

/// Reads of the member, shadowing, and multi-call `*Once` spies that leave
/// the test related even when a prefix replaces the member.
fn member_replacement_unblocked(body: &str, receiver: &str, key: &str) -> bool {
    let uses = member_uses(body, receiver, key);
    uses.reads == 0
        && !owner_destructured(body, receiver)
        && !receiver_redeclared(body, receiver)
        && !(uses.calls > 1 && body.contains("Once("))
}

fn body_prefix_replaces_member(body: &str, whole: &str, receiver: &str, key: &str) -> bool {
    if !member_replacement_unblocked(body, receiver, key) {
        return false;
    }
    let before = member_uses(body, receiver, key)
        .first_call
        .unwrap_or(body.len());
    prefix_replaces_member(&body[..before], whole, receiver, key)
}

/// Whether registered setup hooks still leave a fabricated member replacement
/// active when the test runs, in registration order (#22352).
fn setup_hooks_effectively_replace_member<'a>(
    hooks: impl Iterator<Item = &'a String>,
    body: &str,
    receiver: &str,
    key: &str,
) -> bool {
    if !member_replacement_unblocked(body, receiver, key) {
        return false;
    }
    let body_uses = member_uses(body, receiver, key);
    let mut replaces = false;
    let mut owner_binding_live = true;
    for entry in hooks {
        for statement in legacy_hook_entry_statements(entry) {
            if receiver_redeclared(statement, receiver) || owner_destructured(statement, receiver) {
                owner_binding_live = false;
            }
            let invalidates = statement_invalidates_member_replacement(statement, receiver, key);
            if invalidates {
                replaces = false;
            }
            if invalidates || !owner_binding_live {
                continue;
            }
            if body_uses.calls > 1 && statement.contains("Once(") {
                continue;
            }
            if statement_applies_fabricated_replacement(statement, receiver, key) {
                replaces = true;
            }
        }
    }
    replaces
}

/// Mocha setup hooks are still one combined body per registration; vitest/jest
/// runner hooks are one AST statement per entry (#22352).
fn legacy_hook_entry_statements(entry: &str) -> Vec<&str> {
    if entry.contains(';') {
        top_level_statements(entry)
    } else {
        vec![entry]
    }
}

/// Split legacy combined hook bodies on top-level semicolons.
fn top_level_statements(text: &str) -> Vec<&str> {
    let mut statements = Vec::new();
    let mut start = 0usize;
    let mut depth = 0u32;
    let mut in_single = false;
    let mut in_double = false;
    let mut escape = false;
    for (index, ch) in text.char_indices() {
        if in_single {
            if escape {
                escape = false;
                continue;
            }
            if ch == '\\' {
                escape = true;
                continue;
            }
            if ch == '\'' {
                in_single = false;
            }
            continue;
        }
        if in_double {
            if escape {
                escape = false;
                continue;
            }
            if ch == '\\' {
                escape = true;
                continue;
            }
            if ch == '"' {
                in_double = false;
            }
            continue;
        }
        match ch {
            '\'' => in_single = true,
            '"' => in_double = true,
            '(' | '{' | '[' => depth += 1,
            ')' | '}' | ']' => depth = depth.saturating_sub(1),
            ';' if depth == 0 => {
                let slice = text[start..index].trim();
                if !slice.is_empty() {
                    statements.push(slice);
                }
                start = index + ch.len_utf8();
            }
            _ => {}
        }
    }
    let tail = text[start..].trim();
    if !tail.is_empty() {
        statements.push(tail);
    }
    statements
}

fn statement_opens_control_flow(statement: &str) -> bool {
    let s = statement.trim_start();
    [
        "if ", "if(", "for ", "for(", "while ", "while(", "switch ", "switch(", "try ", "try{",
    ]
    .iter()
    .any(|prefix| s.starts_with(prefix))
}

fn statement_invalidates_member_replacement(statement: &str, receiver: &str, key: &str) -> bool {
    let uses = member_uses(statement, receiver, key);
    RESTORING_WORDS.iter().any(|word| statement.contains(word))
        || receiver_redeclared(statement, receiver)
        || owner_destructured(statement, receiver)
        || assignment_restores_receiver_member(statement, receiver, key)
        || uses.calls > 0
}

/// An assignment of a non-function value puts the real member back.
fn assignment_restores_receiver_member(statement: &str, receiver: &str, key: &str) -> bool {
    if !assigns_receiver_member(statement, receiver, key) {
        return false;
    }
    let Some(rhs) = assignment_rhs(statement, receiver, key) else {
        return false;
    };
    let rhs = rhs.trim();
    !(rhs.starts_with('(') || rhs.starts_with("function") || rhs.starts_with("async "))
}

fn assignment_rhs<'a>(statement: &'a str, receiver: &str, key: &str) -> Option<&'a str> {
    let needle = format!("{receiver}.{key}");
    let index = statement.find(&needle)?;
    let rest = statement[index + needle.len()..].trim_start();
    if !is_plain_assignment(rest) {
        return None;
    }
    Some(rest.trim_start_matches('=').trim_start())
}

fn statement_applies_fabricated_replacement(statement: &str, receiver: &str, key: &str) -> bool {
    let core = hook_statement_core(statement);
    if statement_opens_control_flow(core)
        || declares_local_binding(core)
        || receiver_redeclared(core, receiver)
        || owner_destructured(core, receiver)
        || has_top_level_logical_or_conditional(core)
    {
        return false;
    }
    if assigns_receiver_member(core, receiver, key) {
        return true;
    }
    direct_spy_or_stub_replacement(core, statement, receiver, key)
}

/// A fabricated `spyOn`/`stub` that is the hook statement itself, not nested
/// under another call or callback.
fn direct_spy_or_stub_replacement(core: &str, _whole: &str, receiver: &str, key: &str) -> bool {
    for (word, fabricated) in [("spyOn", true), ("stub", false)] {
        if direct_runner_call_index(core, word).is_none() {
            continue;
        }
        // Indices in `replacement_call` must live in the same string; `core`
        // strips leading `await`/`return` from the hook statement slice.
        if replacement_call(core, core, word, receiver, key, fabricated) {
            return true;
        }
    }
    false
}

fn direct_runner_call_index(core: &str, word: &str) -> Option<usize> {
    let needle = format!("{word}(");
    let index = core.find(&needle)?;
    let before = core[..index].trim();
    if before.is_empty()
        || before == "vi"
        || before == "vi."
        || before == "jest"
        || before == "jest."
        || before.ends_with("sinon.")
    {
        Some(index)
    } else {
        None
    }
}

/// Vitest/Jest may prefix a hook statement with `await` or `return`.
fn hook_statement_core(statement: &str) -> &str {
    let mut text = statement.trim().trim_end_matches(';').trim();
    for prefix in ["await ", "return "] {
        if text.starts_with(prefix) {
            text = text[prefix.len()..].trim_start();
        }
    }
    text.trim_end_matches(';').trim()
}

fn declares_local_binding(statement: &str) -> bool {
    let s = statement.trim_start();
    ["const ", "let ", "var "]
        .iter()
        .any(|keyword| s.starts_with(keyword))
}

fn has_top_level_logical_or_conditional(text: &str) -> bool {
    let mut depth = 0u32;
    let mut in_single = false;
    let mut in_double = false;
    let mut escape = false;
    let mut index = 0usize;
    while index < text.len() {
        let ch = match text[index..].chars().next() {
            Some(ch) => ch,
            None => break,
        };
        let step = ch.len_utf8();
        if in_single {
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '\'' {
                in_single = false;
            }
            index += step;
            continue;
        }
        if in_double {
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_double = false;
            }
            index += step;
            continue;
        }
        if ch == '\'' {
            in_single = true;
            index += step;
            continue;
        }
        if ch == '"' {
            in_double = true;
            index += step;
            continue;
        }
        match ch {
            '(' | '{' | '[' => depth += 1,
            ')' | '}' | ']' => depth = depth.saturating_sub(1),
            '&' if depth == 0 && text[index..].starts_with("&&") => return true,
            '|' if depth == 0 && text[index..].starts_with("||") => return true,
            '?' if depth == 0 => return true,
            _ => {}
        }
        index += step;
    }
    false
}

fn prefix_replaces_member(prefix: &str, whole: &str, receiver: &str, key: &str) -> bool {
    replacement_call(prefix, whole, "spyOn", receiver, key, true)
        || replacement_call(prefix, whole, "stub", receiver, key, false)
        || assigns_receiver_member(prefix, receiver, key)
}

/// Whether a file that imports ubq replaces a member named `key` anywhere, a
/// hook or the module body included, or in a form that names no member
/// (#21703). The object is not compared, so a sibling object's method of the
/// same name is refused too.
fn replaced_in_ubq_file(test: &TypeScriptTest, key: &str) -> bool {
    test.imports_in_file
        .iter()
        .any(|import| import.source == "ubqtest")
        && test
            .member_replacements_in_file
            .iter()
            .any(|name| name == key || name == super::tests_extract::MEMBER_REPLACEMENT_ANY)
}

/// How a body uses `<receiver>.<key>`: calls, and reads that are neither a
/// call nor the target of an assignment.
struct MemberUses {
    calls: usize,
    first_call: Option<usize>,
    reads: usize,
}

fn member_uses(body: &str, receiver: &str, key: &str) -> MemberUses {
    let needle = format!("{receiver}.{key}");
    let mut uses = MemberUses {
        calls: 0,
        first_call: None,
        reads: 0,
    };
    for (idx, _) in body.match_indices(&needle) {
        if body[..idx]
            .chars()
            .next_back()
            .is_some_and(|ch| is_javascript_identifier_char(ch) || ch == '.')
        {
            continue;
        }
        let rest = &body[idx + needle.len()..];
        if rest
            .chars()
            .next()
            .is_some_and(is_javascript_identifier_char)
        {
            continue;
        }
        let rest = rest.trim_start();
        if rest.starts_with('(') {
            uses.calls += 1;
            uses.first_call.get_or_insert(idx);
        } else if !is_plain_assignment(rest)
            && !(rest.starts_with(')') && body[..idx].trim_end().ends_with("expect("))
        {
            // `expect(api.rate).toHaveBeenCalled()` inspects the double and
            // captures nothing; any other read might keep the real function.
            uses.reads += 1;
        }
    }
    uses
}

/// `true` when `rest` opens with a plain `=` (not `==`, `===` or `=>`).
fn is_plain_assignment(rest: &str) -> bool {
    rest.starts_with('=') && !rest.starts_with("==") && !rest.starts_with("=>")
}

/// `true` when the body destructures the receiver (`const { rate } = api`),
/// which can bind the real member before it is replaced.
fn owner_destructured(body: &str, receiver: &str) -> bool {
    let needle = format!("}} = {receiver}");
    body.match_indices(&needle).any(|(idx, _)| {
        !body[idx + needle.len()..]
            .chars()
            .next()
            .is_some_and(|ch| is_javascript_identifier_char(ch) || ch == '.')
    })
}

/// `true` when the body declares the receiver's name itself (`const api =`),
/// so the name may no longer be the imported owner.
fn receiver_redeclared(body: &str, receiver: &str) -> bool {
    ["const ", "let ", "var "].iter().any(|keyword| {
        let needle = format!("{keyword}{receiver}");
        body.match_indices(&needle).any(|(idx, _)| {
            !body[idx + needle.len()..]
                .chars()
                .next()
                .is_some_and(is_javascript_identifier_char)
        })
    })
}

/// `true` when `body` calls `<word>(<receiver>, "<key>", ...)`; with
/// `fabricated`, only when the call's value is fabricated
/// (`.mockReturnValue(...)`, `.mockImplementation(...)`, ...). `whole` is the
/// full test body, where a fabrication on the spy's variable is looked up.
fn replacement_call(
    body: &str,
    whole: &str,
    word: &str,
    receiver: &str,
    key: &str,
    fabricated: bool,
) -> bool {
    let needle = format!("{word}(");
    body.match_indices(&needle).any(|(idx, _)| {
        if body[..idx]
            .chars()
            .next_back()
            .is_some_and(is_javascript_identifier_char)
        {
            return false;
        }
        let after_open = &whole[idx + needle.len()..];
        let Some(close) = balanced_close_offset(after_open) else {
            return false;
        };
        let args = &after_open[..close];
        args.split(',').next().map(str::trim) == Some(receiver)
            && second_argument_literal(args) == Some(key)
            && (!fabricated || owner_spy_call_fabricated(whole, idx, after_open))
    })
}

/// `true` when `body` assigns to `<receiver>.<key>` (`api.rate = fake`).
fn assigns_receiver_member(body: &str, receiver: &str, key: &str) -> bool {
    let needle = format!("{receiver}.{key}");
    body.match_indices(&needle).any(|(idx, _)| {
        let before_ok = !body[..idx]
            .chars()
            .next_back()
            .is_some_and(|ch| is_javascript_identifier_char(ch) || ch == '.');
        let rest = &body[idx + needle.len()..];
        let after_ok = !rest
            .chars()
            .next()
            .is_some_and(is_javascript_identifier_char);
        before_ok && after_ok && is_plain_assignment(rest.trim_start())
    })
}
