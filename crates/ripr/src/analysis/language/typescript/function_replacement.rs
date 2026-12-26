//! A test file that replaces the changed owner function through its module
//! object (#15939).
//!
//! `sinon.stub(ns, 'owner')`, `sinon.replace(ns, 'owner', fake)`,
//! `mock.method(ns, 'owner', fake)`, `jest.replaceProperty(ns, 'owner', fake)`,
//! `ns.owner = fake` and a `spyOn(ns, 'owner')` whose value is fabricated in a
//! hook all swap the function a later `ns.owner(...)` (or, under a CommonJS
//! transpile, a bare named-import call) runs. The assertion then observes the
//! substitute, not the changed code, so no owner-call relation may be
//! credited through that file.
//!
//! The fact is file-wide because the replacement usually sits in a
//! `beforeEach` or at the top level, outside the test body the relation
//! reads. It is text-level and fail-closed: an entry can only withhold a
//! relation. A call-through spy (`vi.spyOn(ns, 'owner')` with no fabrication,
//! `sinon.spy(ns, 'owner')`, a two-argument `mock.method` in a file with no
//! `mockImplementation`) records nothing and still relates.
//!
//! `Object.assign(ns, { owner: fake })` writes the same members (#17990):
//! each key of an object-literal source is recorded on the target, and a
//! source that is not an object literal (or holds a spread or a computed
//! key) may write any member. A write to the module table
//! (`require.cache[...] = ...`) or to the loader (`Module.prototype.require
//! = ...`) can hand a later `require` any substitute module, so either one
//! replaces every member of every object.
//!
//! A write through another name for the module is carried to the import:
//! `const o = ns`, or a parameter of a function declaration called with `ns`
//! (#21857). An index write on the local (`ns[key] = fake`) is read too.
//!
//! Not modeled: a module object read back out of another object
//! (`const o = { ns }; o.ns.owner = fake` records `o`), a replacement made by
//! a helper in another file, and a restore that returns the real function before a sibling test calls it
//! (that sibling loses its relation).

use super::related_tests::{
    awaited_import_binding_before, has_member_call_boundary, is_javascript_identifier_char,
    owner_spy_call_fabricated,
};
use super::{TypeScriptOwner, TypeScriptTest, ts_mask_literals_and_comments};

/// Entry in [`replaced_function_member_names`]: every member of every object
/// may be replaced (a whole-object stub or a computed member name on a target
/// that is not a plain identifier).
pub(crate) const FUNCTION_REPLACEMENT_ANY: &str = "*";

/// Argument lists longer than this are not scanned; the call then replaces
/// every name.
const MAX_ARGUMENT_BYTES: usize = 8192;

/// Bindings followed from a written local back to the import it holds.
const MAX_ALIAS_HOPS: usize = 4;

/// Members the test file replaces with a substitute implementation.
///
/// Entries are one of:
///
/// - `local.name`: the member `name` is replaced on the object reached
///   through the identifier `local` (a plain identifier, the root of a dotted
///   path, or the identifier inside a cast such as `(local as any)`), by a
///   replacement call naming it with a plain string literal or by an
///   assignment `local.name = ...`;
/// - `name`: the same, on a target that is not rooted at an identifier (a
///   call result, an index);
/// - `local.*`: the object reached through `local` is stubbed whole
///   (`sinon.stub(local)`) or through a member name that is not a plain string
///   literal;
/// - [`FUNCTION_REPLACEMENT_ANY`]: the same, on a target that is not rooted
///   at an identifier.
///
/// The recognised replacement calls are `stub`, a three-argument `replace`
/// (a two-argument `replace` is `String.prototype.replace`), `replaceProperty`,
/// a `defineProperty` whose descriptor is not a flags-only object literal,
/// `mock.method` with an implementation argument (or with none when the file
/// mentions `mockImplementation`; an object-literal third argument is Node's
/// options bag and replaces nothing), and a `spyOn` whose value is fabricated
/// anywhere in the file. An `Object.assign` whose target is rooted at an
/// identifier records the keys its sources write, and a module-table or
/// loader write records [`FUNCTION_REPLACEMENT_ANY`] (#17990). A match on a
/// comment line is not read.
///
/// A `replace` whose first argument is an array literal and whose second is
/// not a string literal records nothing (#20570): radash calls its own
/// `_.replace(['a'], item, match)`, and an array written in the call is never
/// the module that holds the owner, whichever function `replace` names. Any
/// other target the text does not place keeps the "any member" entry. A target
/// written as any other new literal is skipped the same way (#20913).
pub(crate) fn replaced_function_member_names(source: &str) -> Vec<String> {
    let mut names = std::collections::BTreeSet::new();
    record_object_assign_writes(source, &mut names);
    if writes_module_table_or_loader(source) {
        names.insert(FUNCTION_REPLACEMENT_ANY.to_string());
    }
    let file_reimplements_mocks = source.contains("mockImplementation");
    for word in [
        "stub",
        "replace",
        "replaceProperty",
        "defineProperty",
        "method",
        "spyOn",
    ] {
        for (idx, _) in source.match_indices(word) {
            let before = source[..idx].chars().next_back();
            let rest = &source[idx + word.len()..];
            if before.is_some_and(is_javascript_identifier_char)
                || rest
                    .chars()
                    .next()
                    .is_some_and(is_javascript_identifier_char)
            {
                continue;
            }
            if word == "method" && !source[..idx].ends_with("mock.") {
                continue;
            }
            if in_comment_line(source, idx) {
                continue;
            }
            let Some(inner) = rest.trim_start().strip_prefix('(') else {
                continue;
            };
            let Some(end) = super::classifier::balanced_close_offset(inner) else {
                continue;
            };
            if end > MAX_ARGUMENT_BYTES {
                names.insert(FUNCTION_REPLACEMENT_ANY.to_string());
                continue;
            }
            let arguments = top_level_arguments(&inner[..end]);
            let replaces = match word {
                "stub" => !arguments.is_empty(),
                "replace" | "replaceProperty" => arguments.len() >= 3,
                // A descriptor that only sets flags keeps the function.
                "defineProperty" => arguments
                    .get(2)
                    .is_some_and(|descriptor| !flags_only_descriptor(descriptor)),
                // A third argument that is an object literal is Node's
                // options bag (`{ times: 1 }`): the original still runs.
                "method" => match arguments.get(2) {
                    Some(third) => arguments.len() >= 4 || !third.starts_with('{'),
                    None => arguments.len() == 2 && file_reimplements_mocks,
                },
                _ => arguments.len() >= 2 && owner_spy_call_fabricated(source, idx, inner),
            };
            if !replaces {
                continue;
            }
            if arguments
                .first()
                .is_some_and(|target| is_new_literal(target))
            {
                continue;
            }
            let target = arguments.first().copied().and_then(root_identifier);
            let member = arguments.get(1).copied().and_then(plain_string_literal);
            if member.is_none()
                && word == "replace"
                && arguments.first().copied().is_some_and(is_array_literal)
            {
                continue;
            }
            names.insert(replacement_entry(target, member));
        }
    }
    record_index_writes(source, &mut names);
    for (idx, _) in source.match_indices('.') {
        let rest = &source[idx + 1..];
        let len: usize = rest
            .chars()
            .take_while(|ch| is_javascript_identifier_char(*ch))
            .map(char::len_utf8)
            .sum();
        if len == 0 || !assignment_follows(&rest[len..]) || in_comment_line(source, idx) {
            continue;
        }
        names.insert(replacement_entry(
            receiver_root_identifier(&source[..idx]),
            Some(&rest[..len]),
        ));
    }
    carry_writes_through_aliases(source, &mut names);
    names.into_iter().collect()
}

/// Whether `argument` is, as a whole, an array literal, with or without a
/// trailing `as` or `satisfies` type. `[ns][0]` and `[ns].at(0)` read an
/// element, which may be a module, and `[] && ns` is its right side.
fn is_array_literal(argument: &str) -> bool {
    let code = ts_mask_literals_and_comments(argument);
    let code = code.trim();
    if !code.starts_with('[') {
        return false;
    }
    let mut depth = 0usize;
    for (at, ch) in code.char_indices() {
        match ch {
            '[' => depth += 1,
            ']' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 {
            let rest = code[at + ch.len_utf8()..].trim_start();
            return rest.is_empty()
                || ((rest.starts_with("as ") || rest.starts_with("satisfies "))
                    && !rest.contains("&&")
                    && !rest.contains('?'));
        }
    }
    false
}

/// What a test file does to the owner function on its module object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OwnerReplacement {
    /// An entry names the owner on a local that may hold its module.
    Named,
    /// The replaced target or the member name is not readable from the text,
    /// so a replacement of the owner cannot be ruled out (#21857).
    NotRuledOut,
}

/// `true` when the test's file replaces the owner function: an entry names
/// the owner (or `default` for a default-exported owner) through a local the
/// file imports or the test body binds with `await import(...)`, or on a
/// target that is not rooted at an identifier. A
/// global or body-local target (`console`, `Date`, a fixture object) is not
/// the owner's module. The import's source is not compared with the owner's
/// module, so a barrel namespace (`import * as lib from '../src'`) is covered
/// and a wrong tie only withholds.
pub(crate) fn owner_function_replaced_in_file(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    graph: &super::ReExportIndex,
) -> bool {
    owner_function_replacement(test, owner, graph).is_some()
}

/// [`owner_function_replaced_in_file`], with whether the file names the owner.
pub(crate) fn owner_function_replacement(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    graph: &super::ReExportIndex,
) -> Option<OwnerReplacement> {
    let names_owner =
        |member: &str| member == owner.name || (owner.exported_as_default && member == "default");
    let mut found = None;
    for entry in test.function_replacements_in_file.iter() {
        let Some((local, member)) = entry.split_once('.') else {
            if entry == FUNCTION_REPLACEMENT_ANY || names_owner(entry) {
                found = Some(OwnerReplacement::NotRuledOut);
            }
            continue;
        };
        let applies = (member == "*" || names_owner(member))
            && !(member == "default" && graph.is_other_default_spy(test, owner, local))
            && (test
                .imports_in_file
                .iter()
                .any(|import| import.local == local)
                || awaited_import_bindings(&test.body_text).any(|binding| binding == local));
        if !applies {
            continue;
        }
        if member != "*" {
            return Some(OwnerReplacement::Named);
        }
        found = Some(OwnerReplacement::NotRuledOut);
    }
    found
}

/// Whether `target` is an array, object, string or number literal (#20913): a
/// new value, never an imported module object. An index or a member of one
/// (`[lib][0]`) may still be such an object.
fn is_new_literal(target: &str) -> bool {
    let mut target = target.trim();
    // `({})` is the literal; `({}, lib)` is `lib` and stays unread.
    while let Some(inner) = target.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
        target = inner.trim();
    }
    let masked = ts_mask_literals_and_comments(target);
    if masked.len() != target.len() {
        return false;
    }
    if target.starts_with(['[', '{']) {
        let chars: Vec<char> = masked.chars().collect();
        return super::effect_target::matching_close(&chars, 0) == Some(chars.len() - 1);
    }
    plain_string_literal(target).is_some()
        || (!target.is_empty() && target.chars().all(|digit| digit.is_ascii_digit()))
}

/// Record the members each `Object.assign(target, source, ...)` writes on a
/// target rooted at an identifier (#17990), or on an inline `require(...)`
/// (#21857). Any other target (`{}`, a call result) builds a new value or is
/// not an imported module object, so it records nothing:
/// `Object.assign({}, defaults, options)` is ordinary code.
fn record_object_assign_writes(source: &str, names: &mut std::collections::BTreeSet<String>) {
    const CALL: &str = "Object.assign";
    for (idx, _) in source.match_indices(CALL) {
        let before = source[..idx].chars().next_back();
        if before.is_some_and(|ch| is_javascript_identifier_char(ch) || ch == '.')
            || in_comment_line(source, idx)
        {
            continue;
        }
        let Some(inner) = source[idx + CALL.len()..].trim_start().strip_prefix('(') else {
            continue;
        };
        let Some(end) = super::classifier::balanced_close_offset(inner) else {
            continue;
        };
        let arguments = if end > MAX_ARGUMENT_BYTES {
            Vec::new()
        } else {
            top_level_arguments(&inner[..end])
        };
        let target = arguments.first().copied().and_then(root_identifier);
        if target.is_none()
            && !arguments
                .first()
                .is_some_and(|first| first.starts_with("require("))
        {
            continue;
        }
        for written in arguments.iter().skip(1) {
            match object_literal_keys(written) {
                Some(keys) => {
                    for key in keys {
                        names.insert(replacement_entry(target, Some(key)));
                    }
                }
                None => {
                    names.insert(replacement_entry(target, None));
                }
            }
        }
    }
}

/// Record `local[key] = ...` and `local['name'] = ...` (#21857). Only an
/// index written directly on an identifier is read: `process.env[key] = ...`
/// writes a nested object, not a module object.
fn record_index_writes(source: &str, names: &mut std::collections::BTreeSet<String>) {
    for (close, _) in source.match_indices(']') {
        if !assignment_follows(&source[close + 1..]) || in_comment_line(source, close) {
            continue;
        }
        // The nearest `[`: a nested index (`local[keys[0]]`) leaves text with
        // no identifier before it, so step out while brackets are unbalanced.
        let mut depth = 0usize;
        let floor = source[..close].rfind('\n').map_or(0, |at| at + 1);
        let Some(open) = source[floor..close]
            .char_indices()
            .rev()
            .find_map(|(at, ch)| match ch {
                ']' => {
                    depth += 1;
                    None
                }
                '[' if depth == 0 => Some(floor + at),
                '[' => {
                    depth -= 1;
                    None
                }
                _ => None,
            })
        else {
            continue;
        };
        let before = &source[..open];
        let Some(local) = trailing_identifier(before) else {
            continue;
        };
        // `a.local[...]` indexes a member, and `const x: Props['size'] = 1`
        // or `const rows: Row[] = []` is a type: only an index that starts a
        // statement or an expression writes through a local.
        let head = before[..before.len() - local.len()].trim_end_matches([' ', '\t']);
        let starts = head.ends_with("else")
            || head
                .chars()
                .next_back()
                .is_none_or(|ch| matches!(ch, '\n' | ';' | '{' | '}' | '(' | ')' | '>' | '='));
        let key = source[open + 1..close].trim();
        if !starts || key.is_empty() {
            continue;
        }
        names.insert(replacement_entry(Some(local), plain_string_literal(key)));
    }
}

/// The identifier `text` ends with, no space between.
fn trailing_identifier(text: &str) -> Option<&str> {
    let len: usize = text
        .chars()
        .rev()
        .take_while(|ch| is_javascript_identifier_char(*ch))
        .map(char::len_utf8)
        .sum();
    (len > 0).then(|| &text[text.len() - len..])
}

/// Carry each recorded write on `o` to the local `o` was bound from (#21857):
/// `const o = lib`, a later `o = lib`, and a parameter `o` of a function
/// declaration the file calls with `lib` in that position. Names are matched
/// in the whole file, with no scopes, so this can only add entries.
fn carry_writes_through_aliases(source: &str, names: &mut std::collections::BTreeSet<String>) {
    if !names.iter().any(|entry| entry.contains('.')) {
        return;
    }
    let masked = ts_mask_literals_and_comments(source);
    let code = masked.as_str();
    let mut aliases: Vec<(&str, &str)> = Vec::new();
    for (at, _) in code.match_indices('=') {
        let Some(name) = trailing_identifier(code[..at].trim_end()) else {
            continue;
        };
        let value = code[at + 1..].trim_start();
        let len = value
            .find(|ch| !is_javascript_identifier_char(ch))
            .unwrap_or(value.len());
        let ends = value[len..]
            .trim_start_matches([' ', '\t'])
            .chars()
            .next()
            .is_none_or(|ch| matches!(ch, ';' | ',' | ')' | '}' | '\r' | '\n'));
        // `const r = lib` with `.call()` on the next line binds the result.
        let chained = value[len..].trim_start().starts_with('.');
        if len > 0 && ends && !chained && !assigned_member(code[..at].trim_end(), name) {
            aliases.push((name, &value[..len]));
        }
    }
    for (at, keyword) in code.match_indices("function ") {
        let rest = &code[at + keyword.len()..];
        let len = rest
            .find(|ch| !is_javascript_identifier_char(ch))
            .unwrap_or(rest.len());
        let name = &rest[..len];
        let Some(parameters) = call_arguments(&rest[len..]) else {
            continue;
        };
        if name.is_empty() || parameters.is_empty() {
            continue;
        }
        // Only a function whose parameter is written needs its calls read.
        let written: Vec<(usize, &str)> = parameters
            .iter()
            .enumerate()
            .filter_map(|(position, parameter)| {
                let len = parameter
                    .find(|ch| !is_javascript_identifier_char(ch))
                    .unwrap_or(parameter.len());
                let parameter = &parameter[..len];
                names
                    .iter()
                    .any(|entry| entry.split_once('.').is_some_and(|(l, _)| l == parameter))
                    .then_some((position, parameter))
            })
            .collect();
        if written.is_empty() {
            continue;
        }
        for (call, _) in code.match_indices(name) {
            if code[..call]
                .chars()
                .next_back()
                .is_some_and(is_javascript_identifier_char)
                || code[..call].ends_with("function ")
            {
                continue;
            }
            let Some(arguments) = call_arguments(&code[call + name.len()..]) else {
                continue;
            };
            for (position, parameter) in &written {
                if let Some(local) = arguments.get(*position).copied().and_then(root_identifier) {
                    aliases.push((*parameter, local));
                }
            }
        }
    }
    // Each round follows one more binding; a longer chain is not followed.
    for _ in 0..MAX_ALIAS_HOPS {
        let carried: Vec<String> = names
            .iter()
            .filter_map(|entry| entry.split_once('.'))
            .flat_map(|(local, member)| {
                aliases
                    .iter()
                    .filter(move |(name, value)| *name == local && *value != local)
                    .map(move |(_, value)| format!("{value}.{member}"))
            })
            .collect();
        let before = names.len();
        names.extend(carried);
        if names.len() == before {
            break;
        }
    }
}

/// Whether `text` ends in a member (`a.name`) rather than the local `name`.
fn assigned_member(text: &str, name: &str) -> bool {
    text[..text.len() - name.len()].trim_end().ends_with('.')
}

/// The top-level arguments when `text` starts with a parenthesised list of
/// readable length.
fn call_arguments(text: &str) -> Option<Vec<&str>> {
    let inner = text.trim_start().strip_prefix('(')?;
    let end = super::classifier::balanced_close_offset(inner)?;
    (end <= MAX_ARGUMENT_BYTES).then(|| top_level_arguments(&inner[..end]))
}

/// The keys of an object literal's top-level properties: `a` for `a: 1`,
/// `a` (shorthand), `a() {}`, `async a() {}` and `'a': 1`. `None` when
/// `argument` is not an object literal or holds a spread or a computed key,
/// whose names are not readable from the text.
fn object_literal_keys(argument: &str) -> Option<Vec<&str>> {
    let inner = argument.trim().strip_prefix('{')?.strip_suffix('}')?;
    let mut keys = Vec::new();
    for property in top_level_arguments(inner) {
        if property.starts_with("...") || property.starts_with('[') {
            return None;
        }
        if let Some(quoted) = property
            .split_once(':')
            .and_then(|(key, _)| plain_string_literal(key.trim()))
        {
            keys.push(quoted);
            continue;
        }
        let head = property.split([':', '(']).next().unwrap_or(property).trim();
        let key = head.split_whitespace().next_back()?;
        let key = key.trim_start_matches('*');
        if key.is_empty() || !key.chars().all(is_javascript_identifier_char) {
            return None;
        }
        keys.push(key);
    }
    Some(keys)
}

/// `true` when the file assigns an entry of the CommonJS module table
/// (`require.cache[key] = ...`) or replaces the loader
/// (`Module.prototype.require = ...`). A `delete require.cache[key]` only
/// forces a fresh load of the real module and is not a write. Text inside
/// a string, template or comment is not code and is not read.
fn writes_module_table_or_loader(source: &str) -> bool {
    // Read code only: a string or comment that spells a table write
    // (`const example = "require.cache[id] = stub"`) writes nothing. When
    // the mask cannot keep offsets, the raw text is read, which only
    // withholds.
    let masked = ts_mask_literals_and_comments(source);
    let source = if masked.len() == source.len() {
        masked.as_str()
    } else {
        source
    };
    const TABLE: &str = "require.cache[";
    let table_write = source.match_indices(TABLE).any(|(idx, _)| {
        if in_comment_line(source, idx) {
            return false;
        }
        let rest = &source[idx + TABLE.len()..];
        let mut depth = 1usize;
        for (offset, ch) in rest.char_indices() {
            match ch {
                '[' => depth += 1,
                ']' => {
                    depth -= 1;
                    if depth == 0 {
                        return assignment_follows(&rest[offset + 1..]);
                    }
                }
                _ => {}
            }
        }
        false
    });
    const LOADER: &str = ".prototype.require";
    table_write
        || source.match_indices(LOADER).any(|(idx, _)| {
            !in_comment_line(source, idx) && assignment_follows(&source[idx + LOADER.len()..])
        })
}

/// `true` when the line holding `idx` is a comment up to `idx`: it starts
/// with `//`, `/*` or a block comment's leading `*`. A trailing comment and
/// a block comment line with no leading `*` are still read, which only
/// withholds.
fn in_comment_line(source: &str, idx: usize) -> bool {
    let line_start = source[..idx].rfind('\n').map_or(0, |offset| offset + 1);
    let prefix = source[line_start..idx].trim_start();
    prefix.starts_with("//") || prefix.starts_with("/*") || prefix.starts_with('*')
}

/// `true` when a `defineProperty` descriptor is an object literal that
/// supplies no `value`, `get` or `set`, so the property keeps its function.
/// Any other descriptor (an identifier, a call, a spread) may replace it.
fn flags_only_descriptor(descriptor: &str) -> bool {
    descriptor.starts_with('{')
        && !descriptor.contains("...")
        && !["value", "get", "set"].iter().any(|key| {
            descriptor.match_indices(key).any(|(at, _)| {
                !descriptor[..at]
                    .chars()
                    .next_back()
                    .is_some_and(is_javascript_identifier_char)
                    && !descriptor[at + key.len()..]
                        .chars()
                        .next()
                        .is_some_and(is_javascript_identifier_char)
            })
        })
}

/// Locals a test body binds with `const m = await import("...")`, the
/// declarator form the dynamic-import relation credits a call through.
fn awaited_import_bindings(body: &str) -> impl Iterator<Item = String> + '_ {
    body.match_indices("import(")
        .filter_map(move |(at, _)| awaited_import_binding_before(body, at))
}

/// The entry for a replacement of `member` (every member when `None`) on
/// the object rooted at `target` (any object when `None`).
fn replacement_entry(target: Option<&str>, member: Option<&str>) -> String {
    match (target, member) {
        (Some(local), Some(member)) => format!("{local}.{member}"),
        (Some(local), None) => format!("{local}.*"),
        (None, Some(member)) => member.to_string(),
        (None, None) => FUNCTION_REPLACEMENT_ANY.to_string(),
    }
}

/// The identifier a target expression is rooted at once wrapping
/// parentheses, an `as` cast and a non-null `!` are removed: `d` for `d`,
/// `(d as any)` and `d!`, `a` for `a.b`. `None` for a call result, an index
/// or any other expression.
pub(crate) fn root_identifier(argument: &str) -> Option<&str> {
    let mut text = argument.trim();
    while let Some(inner) = text.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
        text = inner.trim();
    }
    let text = text.split(" as ").next().unwrap_or(text).trim();
    let text = text.strip_suffix('!').unwrap_or(text);
    let path = !text.is_empty()
        && text
            .chars()
            .all(|ch| is_javascript_identifier_char(ch) || ch == '.');
    let root = text.split('.').next().unwrap_or_default();
    (path && !root.is_empty()).then_some(root)
}

/// The root identifier of the receiver expression ending `before` (the text
/// up to a member `.`): `d` for `d`, `a` for `a.b`, `d` for `(d as any)`.
/// `None` for a call result, an index or any other receiver.
fn receiver_root_identifier(before: &str) -> Option<&str> {
    let before = before.trim_end();
    if before.ends_with(')') {
        let mut depth = 0usize;
        for (at, ch) in before.char_indices().rev() {
            match ch {
                ')' => depth += 1,
                '(' => {
                    depth -= 1;
                    if depth == 0 {
                        // A call (`f(x).name = ...`) has a callee before the
                        // parenthesis; a cast or grouping does not.
                        if !has_member_call_boundary(before, at) {
                            return None;
                        }
                        return root_identifier(&before[at..]);
                    }
                }
                _ => {}
            }
        }
        return None;
    }
    let chain_len: usize = before
        .chars()
        .rev()
        .take_while(|ch| is_javascript_identifier_char(*ch) || *ch == '.')
        .map(char::len_utf8)
        .sum();
    let chain = &before[before.len() - chain_len..];
    let root = chain.split('.').next().unwrap_or_default();
    let anchored = before[..before.len() - chain_len]
        .chars()
        .next_back()
        .is_none_or(|ch| !matches!(ch, ')' | ']' | '?'));
    (anchored && !root.is_empty() && !chain.starts_with('.')).then_some(root)
}

/// `true` when `after` starts a plain or compound assignment rather than a
/// comparison or an arrow.
fn assignment_follows(after: &str) -> bool {
    let after = after.trim_start();
    let compound = ["||=", "&&=", "??="];
    (after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>"))
        || compound.iter().any(|operator| after.starts_with(operator))
}

/// The top-level arguments of a call's argument text, string-aware. A
/// trailing comma adds no argument.
pub(crate) fn top_level_arguments(arguments: &str) -> Vec<&str> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut start = 0usize;
    let mut parts = Vec::new();
    for (offset, ch) in arguments.char_indices() {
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
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(arguments[start..offset].trim());
                start = offset + 1;
            }
            _ => {}
        }
    }
    let last = arguments[start..].trim();
    if !last.is_empty() {
        parts.push(last);
    }
    parts
}

/// The content of `argument` when it is a plain string literal with no
/// escape and no template interpolation, else `None`.
fn plain_string_literal(argument: &str) -> Option<&str> {
    let quote = argument
        .chars()
        .next()
        .filter(|ch| matches!(ch, '"' | '\'' | '`'))?;
    let inner = argument.strip_prefix(quote)?.strip_suffix(quote)?;
    let interpolated = quote == '`' && inner.contains("${");
    (!inner.is_empty() && !inner.contains(quote) && !inner.contains('\\') && !interpolated)
        .then_some(inner)
}
