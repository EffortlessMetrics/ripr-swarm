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
//! key) may write any member. A write to the loader
//! (`Module.prototype.require = ...`) can hand a later `require` any
//! substitute module, so it replaces every member of every object. A write to
//! the module table (`require.cache[key] = ...`) does the same for an owner
//! whose module `key` may name (#21706): only a key read as a relative or
//! bare string whose last segment differs from the owner's module name is
//! ruled out, because the table is keyed by absolute resolved file names, and
//! only when the file reaches the table by no other means and names no loader
//! hook.
//!
//! A write that needs the syntax tree is read by [`super::replacement_flow`]
//! (#21857): an index write (`ns[key] = fake`) and a write through another
//! binding of the module (`const o = ns`, or a parameter of a local helper
//! called with `ns`). `require('../src/m')[key] = fake` is read there too.
//! `replace('../src/m', { owner: fake })` names the module by its path and
//! counts wherever the helper is written (#22786).
//!
//! Not modeled: a module object read back out of another object
//! (`const o = { ns }; o.ns.owner = fake`) or array, `Reflect.set`,
//! `Object.defineProperties`, a helper run through `.call`, a replacement made
//! by a helper in another file, and a restore that returns the real function
//! before a sibling test calls it (that sibling loses its relation).

use std::collections::BTreeMap;

use oxc_ast::ast::{
    BindingIdentifier, BindingPattern, Expression, Program, VariableDeclarationKind,
    VariableDeclarator,
};
use oxc_ast_visit::Visit;

use super::paths::is_relative_specifier;
use super::related_tests::{
    awaited_import_binding_before, has_member_call_boundary, is_javascript_identifier_char,
    owner_spy_call_fabricated,
};
use super::{TypeScriptOwner, TypeScriptTest, ts_mask_literals_and_comments};

/// Entry in [`replaced_function_member_names`]: every member of every object
/// may be replaced (a whole-object stub or a computed member name on a target
/// that is not a plain identifier).
pub(crate) const FUNCTION_REPLACEMENT_ANY: &str = "*";

/// Prefix of the entry for a module-table write (#21706). It is followed by
/// `*` when the key may name any module, else by the last segment of the
/// key without its script extension. Dots are written as `,` so that no
/// consumer of the `local.member` forms reads the entry as one.
const TABLE_WRITE: &str = "!table:";

/// What in a test file may replace the owner function, the clearest first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum OwnerReplacement {
    /// A replacement names the owner on a local that may hold its module.
    Named,
    /// The replaced target or the member name is not readable from the text,
    /// so a replacement of the owner cannot be ruled out (#21857).
    NotRuledOut,
    /// A loader write or a whole-object replacement that names no member.
    Unnamed,
    /// A module-table write whose key may name the owner's module.
    ModuleTable,
}

/// Argument lists longer than this are not scanned; the call then replaces
/// every name.
const MAX_ARGUMENT_BYTES: usize = 8192;

/// Member of an entry whose member name is not read and whose object must be
/// the owner's module (#21857): `data[key] = 1` on another module's object
/// replaces nothing here.
pub(super) const WHOLE_MODULE_ANY: &str = "[]";

/// Start of the object part of an entry on a module loaded in place. The
/// specifier follows with each `.` written as `,`, so that every reader of
/// `local.member` still splits the entry at the member.
const LOADED_MODULE: &str = "require(";

/// The object part of an entry on the module `specifier` loads.
pub(super) fn loaded_module_name(specifier: &str) -> String {
    format!("{LOADED_MODULE}{})", specifier.replace('.', ","))
}

/// The specifier [`loaded_module_name`] was given.
fn loaded_module_specifier(local: &str) -> Option<String> {
    let specifier = local.strip_prefix(LOADED_MODULE)?.strip_suffix(')')?;
    Some(specifier.replace(',', "."))
}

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
/// - `local.[]`: an index write with a key that is not read, or an unread
///   member written through another binding of `local` (#21857). It counts
///   only when `local` holds the owner's module;
/// - `require(<specifier>).member` and `.[]`: the same on a module loaded in
///   place;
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
/// identifier records the keys its sources write, a loader write records
/// [`FUNCTION_REPLACEMENT_ANY`] (#17990) and a module-table write records a
/// [`TABLE_WRITE`] entry for its key (#21706). `string_consts` is
/// [`sole_string_consts`] of the file. A match on a comment line is not read.
///
/// A `replace` whose first argument is an array literal and whose second is
/// not a string literal records nothing (#20570): radash calls its own
/// `_.replace(['a'], item, match)`, and an array written in the call is never
/// the module that holds the owner, whichever function `replace` names. Any
/// other target the text does not place keeps the "any member" entry. A target
/// written as any other literal that can neither hold nor name a module is
/// skipped the same way (#20913).
pub(crate) fn replaced_function_member_names(source: &str, program: &Program<'_>) -> Vec<String> {
    let mut names = std::collections::BTreeSet::new();
    let mut calls = Vec::new();
    record_object_assign_writes(source, &mut names, &mut calls);
    // Only a module-table write reads a key from a `const` (#21706).
    let table_keys = if source.contains("require.cache[") {
        sole_string_consts(program)
    } else {
        BTreeMap::new()
    };
    record_module_table_and_loader_writes(source, &table_keys, &mut names);
    if super::tests_extract::ubq_replaces_an_unnamed_member(source) {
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
            if let ("replace", [specifier, members]) = (word, arguments.as_slice()) {
                names.extend(module_helper_writes(specifier, members, before));
            }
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
            if arguments.first().is_some_and(|target| {
                // `Object.defineProperty` writes the literal itself; a
                // helper may write what the literal holds or names.
                let itself = word == "defineProperty"
                    && ["Object.", "Reflect."]
                        .iter()
                        .any(|object| source[..idx].ends_with(object));
                is_literal(target) && (itself || !may_lead_to_a_module(target))
            }) {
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
            if let Some(first) = arguments.first() {
                record_call_write(source, first, member, &mut calls);
            }
            names.insert(replacement_entry(target, member));
        }
    }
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
    names.extend(super::replacement_flow::flowing_writes(program, calls));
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

/// `true` when the test's file replaces the owner function, see
/// [`owner_replacement_in_file`].
pub(crate) fn owner_function_replaced_in_file(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    graph: &super::ReExportIndex,
) -> bool {
    owner_replacement_in_file(test, owner, graph).is_some()
}

/// How the test's file may replace the owner function: an entry names the
/// owner (or `default` for a default-exported owner) through a local the
/// file imports or the test body binds with `await import(...)`, or on a
/// target that is not rooted at an identifier. A global or body-local target
/// (`console`, `Date`, a fixture object) is not the owner's module. The
/// import's source is not compared with the owner's module, so a barrel
/// namespace (`import * as lib from '../src'`) is covered and a wrong tie
/// only withholds. An entry that names the owner is preferred over an
/// unnamed replacement, and that over a module-table write.
pub(crate) fn owner_replacement_in_file(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    graph: &super::ReExportIndex,
) -> Option<OwnerReplacement> {
    owner_replacement_beside(test, owner, graph, &|local| {
        graph.is_other_default_spy(test, owner, local)
    })
}

/// [`owner_replacement_in_file`], where `other_default` names the locals whose
/// `default` is the export of another module. The note about a replaced owner
/// (#21730) resolves the import there; credit does not.
pub(crate) fn owner_replacement_beside(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    graph: &super::ReExportIndex,
    other_default: &dyn Fn(&str) -> bool,
) -> Option<OwnerReplacement> {
    let names_owner =
        |member: &str| member == owner.name || (owner.exported_as_default && member == "default");
    let mut found: Option<OwnerReplacement> = None;
    let mut note = |replacement: OwnerReplacement| {
        found = Some(found.map_or(replacement, |known| known.min(replacement)));
    };
    for entry in test.function_replacements_in_file.iter() {
        if entry == FUNCTION_REPLACEMENT_ANY {
            note(OwnerReplacement::Unnamed);
            continue;
        }
        if entry.starts_with(TABLE_WRITE) {
            if table_write_may_replace(entry, owner) {
                note(OwnerReplacement::ModuleTable);
            }
            continue;
        }
        let Some((local, member)) = entry.split_once('.') else {
            if names_owner(entry) {
                note(OwnerReplacement::NotRuledOut);
            }
            continue;
        };
        let whole = member == WHOLE_MODULE_ANY;
        let applies = if let Some(specifier) = loaded_module_specifier(local) {
            (whole || member == "*" || names_owner(member))
                && graph.module_may_hold_owner(&test.file, &specifier, &owner.file)
        } else if whole {
            test.imports_in_file.iter().any(|import| {
                import.local == local
                    && (import.namespace || import.imported.as_deref() == Some("default"))
                    && graph.module_may_hold_owner(&test.file, &import.source, &owner.file)
            })
        } else {
            (member == "*" || names_owner(member))
                && !(member == "default" && other_default(local))
                && (test
                    .imports_in_file
                    .iter()
                    .any(|import| import.local == local)
                    || awaited_import_bindings(&test.body_text).any(|binding| binding == local))
        };
        if !applies {
            continue;
        }
        if !whole && member != "*" {
            return Some(OwnerReplacement::Named);
        }
        note(OwnerReplacement::NotRuledOut);
    }
    found
}

/// The writes of a helper that replaces members of the module a path names:
/// `replace('../src/m', { total: fake })` (#22786). The same call on a text,
/// `path.replace('../src/m', to)`, never passes an object literal.
fn module_helper_writes(specifier: &str, members: &str, before: Option<char>) -> Vec<String> {
    let Some(path) = plain_string_literal(specifier).filter(|path| is_relative_specifier(path))
    else {
        return Vec::new();
    };
    let module = loaded_module_name(path);
    match object_literal_keys(members) {
        Some(keys) => keys
            .into_iter()
            .map(|key| replacement_entry(Some(&module), Some(key)))
            .collect(),
        None if before == Some('.') && !members.starts_with('{') => Vec::new(),
        None => vec![replacement_entry(Some(&module), None)],
    }
}

/// Whether `target` is an array, object, string or number literal (#20913).
/// An index or a member of one (`[lib][0]`) is not.
fn is_literal(target: &str) -> bool {
    let target = without_parentheses(target);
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

/// Whether a helper given the literal `target` may reach a module through it
/// (#21857): a string that can be a specifier (`stub('../src/m', ..)`), or an
/// array or object that holds a name or such a string
/// (`stub({ mod: m, size: fake })`).
fn may_lead_to_a_module(target: &str) -> bool {
    let target = without_parentheses(target);
    if let Some(text) = plain_string_literal(target) {
        return may_be_specifier(text);
    }
    if !target.starts_with(['[', '{']) {
        return false;
    }
    // Quoted text, then what the mask leaves of the code.
    let masked = ts_mask_literals_and_comments(target);
    if masked.len() != target.len() || masked.contains('`') {
        return true;
    }
    let mut opened: Option<(usize, char)> = None;
    for (at, ch) in masked.char_indices() {
        match opened {
            Some((start, quote)) if ch == quote => {
                let key = masked[at + 1..].trim_start().starts_with(':');
                if !key && may_be_specifier(&target[start + 1..at]) {
                    return true;
                }
                opened = None;
            }
            None if matches!(ch, '\'' | '"') => opened = Some((at, ch)),
            _ => {}
        }
    }
    let mut rest = masked.as_str();
    while let Some(start) = rest.find(is_javascript_identifier_char) {
        let word = &rest[start..];
        let len = word
            .find(|ch| !is_javascript_identifier_char(ch))
            .unwrap_or(word.len());
        let (word, after) = word.split_at(len);
        let plain = word.starts_with(|ch: char| ch.is_ascii_digit())
            || matches!(word, "true" | "false" | "null" | "undefined")
            || after.trim_start().starts_with(':');
        if !plain {
            return true;
        }
        rest = after;
    }
    false
}

/// Whether a string can name a module: a path or a package, with no space.
fn may_be_specifier(text: &str) -> bool {
    text.starts_with(['.', '/', '@', '#', '~'])
        || (text.starts_with(|ch: char| ch.is_ascii_alphabetic())
            && !text.contains(char::is_whitespace))
}

/// `target` without the parentheses around all of it: `({})` is `{}`, and
/// `({}, lib)` is left as `{}, lib`, which is no literal.
fn without_parentheses(target: &str) -> &str {
    let mut target = target.trim();
    while let Some(inner) = target.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
        target = inner.trim();
    }
    target
}

/// Note a replacement call on a plain name, for the bindings that hold the
/// same object. `argument` is a slice of `source`.
fn record_call_write(
    source: &str,
    argument: &str,
    member: Option<&str>,
    calls: &mut Vec<super::replacement_flow::CallWrite>,
) {
    let Some(name) = root_identifier(argument) else {
        return;
    };
    let whole = argument
        .split(" as ")
        .next()
        .is_some_and(|object| !object.contains('.'));
    let start = argument.as_ptr() as usize - source.as_ptr() as usize;
    if let (true, Some(at)) = (whole, argument.find(name)) {
        calls.push(super::replacement_flow::CallWrite {
            at: start + at,
            name: name.to_string(),
            member: member.map(str::to_string),
        });
    }
}

/// `true` when the test's file replaces the export `name` of a module it
/// imports: a further name its module gives the owner (#21415).
pub(crate) fn exported_name_replaced_in_file(test: &TypeScriptTest, name: &str) -> bool {
    test.function_replacements_in_file.iter().any(|entry| {
        entry.split_once('.').is_some_and(|(local, member)| {
            (member == name || member == "*")
                && test
                    .imports_in_file
                    .iter()
                    .any(|import| import.local == local)
        })
    })
}

/// `true` when `entry` is a module-table write whose key may name the
/// owner's module: an unreadable key, or one ending in the module's file
/// stem (the directory name too for an `index` module). Case is ignored.
pub(crate) fn table_write_may_replace(entry: &str, owner: &TypeScriptOwner) -> bool {
    let Some(key) = entry.strip_prefix(TABLE_WRITE) else {
        return false;
    };
    if key == "*" {
        return true;
    }
    let names = |part: Option<&std::ffi::OsStr>| {
        part.and_then(std::ffi::OsStr::to_str)
            .is_some_and(|part| part.replace('.', ",").eq_ignore_ascii_case(key))
    };
    let stem = owner.file.file_stem();
    names(stem)
        || (stem.is_some_and(|stem| stem == "index")
            && names(owner.file.parent().and_then(std::path::Path::file_name)))
}

/// The names the file binds exactly once, as a `const` initialised with a
/// string literal or a template without substitutions. Any other binding of
/// the same name anywhere in the file (a parameter, a second declaration, an
/// import) drops it, so a reference to the name reads that string.
pub(crate) fn sole_string_consts(program: &Program<'_>) -> BTreeMap<String, String> {
    #[derive(Default)]
    struct Bindings {
        count: BTreeMap<String, usize>,
        strings: BTreeMap<String, String>,
    }
    impl<'a> Visit<'a> for Bindings {
        fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
            *self.count.entry(id.name.to_string()).or_default() += 1;
        }

        fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
            if declarator.kind == VariableDeclarationKind::Const
                && let BindingPattern::BindingIdentifier(id) = &declarator.id
            {
                let value = match &declarator.init {
                    Some(Expression::StringLiteral(literal)) => Some(literal.value.to_string()),
                    Some(Expression::TemplateLiteral(template))
                        if template.expressions.is_empty() =>
                    {
                        template
                            .quasis
                            .first()
                            .and_then(|quasi| quasi.value.cooked.as_ref())
                            .map(ToString::to_string)
                    }
                    _ => None,
                };
                if let Some(value) = value {
                    self.strings.insert(id.name.to_string(), value);
                }
            }
            oxc_ast_visit::walk::walk_variable_declarator(self, declarator);
        }
    }
    let mut bindings = Bindings::default();
    bindings.visit_program(program);
    let Bindings { count, mut strings } = bindings;
    strings.retain(|name, _| count.get(name) == Some(&1));
    strings
}

/// Record the members each `Object.assign(target, source, ...)` writes on a
/// target rooted at an identifier (#17990), or on an inline `require(...)`
/// (#21857). Any other target (`{}`, a call result) builds a new value or is
/// not an imported module object, so it records nothing:
/// `Object.assign({}, defaults, options)` is ordinary code.
fn record_object_assign_writes(
    source: &str,
    names: &mut std::collections::BTreeSet<String>,
    calls: &mut Vec<super::replacement_flow::CallWrite>,
) {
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
        let Some(&first) = arguments.first() else {
            continue;
        };
        let loaded = without_parentheses(first)
            .strip_prefix("require(")
            .and_then(|call| call.strip_suffix(')'))
            .and_then(|specifier| plain_string_literal(specifier.trim()))
            .map(loaded_module_name);
        let Some(target) = root_identifier(first).or(loaded.as_deref()) else {
            continue;
        };
        for written in arguments.iter().skip(1) {
            let members = match object_literal_keys(written) {
                Some(keys) => keys.into_iter().map(Some).collect(),
                None => vec![None],
            };
            for member in members {
                record_call_write(source, first, member, calls);
                names.insert(replacement_entry(Some(target), member));
            }
        }
    }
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

/// Record each assignment to an entry of the CommonJS module table
/// (`require.cache[key] = ...`) as a [`TABLE_WRITE`] entry, and a replaced
/// loader (`Module.prototype.require = ...`, `Module._load = ...`) as
/// [`FUNCTION_REPLACEMENT_ANY`]. The key is read (#21706) only when every
/// mention of the table is a subscript write or a `delete`; with any other
/// mention, or a resolver or loader hook, each write may name any module.
/// A `delete require.cache[key]` alone only forces a fresh load of the real
/// module and is not a write. Text inside a string, template or comment is
/// not code and is not read for writes.
fn record_module_table_and_loader_writes(
    source: &str,
    string_consts: &BTreeMap<String, String>,
    names: &mut std::collections::BTreeSet<String>,
) {
    // Read code only: a string or comment that spells a table write
    // (`const example = "require.cache[id] = stub"`) writes nothing. When
    // the mask cannot keep offsets, the raw text is read, which only
    // withholds.
    let masked = super::classifier::ts_mask_keeping_byte_offsets(source);
    let code = if masked.len() == source.len() {
        masked.as_str()
    } else {
        source
    };
    let writes_table = code.match_indices("require.cache[").any(|(idx, table)| {
        !in_comment_line(code, idx)
            && subscript_end(&code[idx + table.len()..])
                .is_some_and(|end| assignment_follows(&code[idx + table.len() + end + 1..]))
    });
    if writes_table {
        record_table_keys(source, code, string_consts, names);
    }
    const LOADER: &str = ".prototype.require";
    if code.match_indices(LOADER).any(|(idx, _)| {
        !in_comment_line(code, idx) && assignment_follows(&code[idx + LOADER.len()..])
    }) || loader_hooks::replaces_loads(source, code)
    {
        names.insert(FUNCTION_REPLACEMENT_ANY.to_string());
    }
}

/// Names that can redirect what a later `require` loads, so no key then says
/// which module a table write replaces.
const LOADER_HOOKS: [&str; 7] = [
    "_resolveFilename",
    "_findPath",
    "_load",
    "_extensions",
    "_pathCache",
    "registerHooks",
    "extensions",
];

/// `true` when the file names a resolver or loader hook. The unmasked text is
/// read, because a hook is often named by a string
/// (`sinon.stub(Module, '_resolveFilename')`); a comment or an unrelated
/// string that spells one only withholds.
fn names_loader_hook(source: &str) -> bool {
    // `extensions` alone is an ordinary word: only `require.extensions` and
    // `Module.extensions` count.
    let hook = LOADER_HOOKS.iter().any(|hook| {
        word_offsets(source, hook).any(|at| {
            *hook != "extensions"
                || source[..at].ends_with("require.")
                || source[..at].ends_with("Module.")
        })
    });
    // `register` from `node:module` installs resolve and load hooks.
    hook || (["node:module", "'module'", "\"module\""]
        .iter()
        .any(|specifier| source.contains(specifier))
        && word_offsets(source, "register").next().is_some())
}

/// Offsets of `word` in `text` where no identifier character adjoins it.
fn word_offsets<'a>(text: &'a str, word: &'a str) -> impl Iterator<Item = usize> + 'a {
    text.match_indices(word).filter_map(move |(at, _)| {
        let joined = text[..at]
            .chars()
            .next_back()
            .is_some_and(is_javascript_identifier_char)
            || text[at + word.len()..]
                .chars()
                .next()
                .is_some_and(is_javascript_identifier_char);
        (!joined).then_some(at)
    })
}

/// The offset of the `]` closing a subscript whose text starts `after` its `[`.
fn subscript_end(after: &str) -> Option<usize> {
    let mut depth = 1usize;
    for (offset, ch) in after.char_indices() {
        match ch {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// Record the entries of a file that writes `require.cache`: one per
/// subscript write of `require.cache` or `Module._cache`, carrying its key,
/// and an any-module entry when the table is reached any other way (a
/// property write on an entry, an alias, `Object.assign`, a reassignment, a
/// read, `require` held as a value).
fn record_table_keys(
    source: &str,
    code: &str,
    string_consts: &BTreeMap<String, String>,
    names: &mut std::collections::BTreeSet<String>,
) {
    let any = format!("{TABLE_WRITE}*");
    // `createRequire(...)` builds a `require` that may be held under any name,
    // so its `.cache` is not told apart from another object's.
    let unread = names_loader_hook(source) || word_offsets(code, "createRequire").next().is_some();
    // `require` passed or bound as a value can reach `.cache` under a name
    // this scan does not follow (`const r = require`, `require['cache']`).
    let require_escapes = word_offsets(code, "require").any(|at| {
        let before = code[..at].trim_end();
        let after = code[at + "require".len()..].trim_start();
        let declared = ["const", "let", "var", "typeof"]
            .iter()
            .any(|keyword| before.ends_with(keyword));
        !in_comment_line(code, at)
            && !before.ends_with('.')
            && !declared
            && !after.starts_with(['(', '.', '?'])
    });
    if require_escapes {
        names.insert(any.clone());
    }
    for word in ["cache", "_cache"] {
        for at in word_offsets(code, word) {
            if in_comment_line(code, at) {
                continue;
            }
            let before = code[..at].trim_end();
            // `_cache` is the loader's table on any receiver; `cache` only as
            // a member of `require`.
            if word == "cache" {
                let Some(receiver) = before.strip_suffix('.') else {
                    continue;
                };
                let receiver = receiver.trim_end().trim_end_matches('?').trim_end();
                let of_require = word_offsets(receiver, "require")
                    .last()
                    .is_some_and(|start| start + "require".len() == receiver.len());
                if !of_require {
                    continue;
                }
            }
            let Some(inner) = code[at + word.len()..].trim_start().strip_prefix('[') else {
                names.insert(any.clone());
                continue;
            };
            let Some(end) = subscript_end(inner) else {
                names.insert(any.clone());
                continue;
            };
            let after = inner[end + 1..].trim_start();
            if assignment_follows(after) {
                // The key is read from the unmasked text.
                let start = code.len() - inner.len();
                let key = source
                    .get(start..start + end)
                    .filter(|_| !unread)
                    .and_then(|key| table_key_segment(key.trim(), string_consts));
                names.insert(format!("{TABLE_WRITE}{}", key.as_deref().unwrap_or("*")));
                continue;
            }
            // A `delete` of the whole entry only forces a fresh load.
            let mut head = before;
            while let Some(receiver) = head.strip_suffix('.') {
                head = receiver
                    .trim_end()
                    .trim_end_matches('?')
                    .trim_end_matches(is_javascript_identifier_char)
                    .trim_end();
            }
            let deletes = head.strip_suffix("delete").is_some_and(|rest| {
                !rest
                    .chars()
                    .next_back()
                    .is_some_and(is_javascript_identifier_char)
            });
            if !deletes || after.starts_with(['.', '[', '(', '?']) {
                names.insert(any.clone());
            }
        }
    }
}

/// The last segment, without its script extension, of a module-table key
/// read as a plain string literal or a [`sole_string_consts`] name. `None`
/// when the key may name any module: any other expression, or an absolute
/// path, which could name a module that re-exports the owner.
fn table_key_segment(key: &str, string_consts: &BTreeMap<String, String>) -> Option<String> {
    let value = plain_string_literal(key).or_else(|| string_consts.get(key).map(String::as_str))?;
    if value.starts_with(['/', '\\']) || value.contains([':', '\\']) {
        return None;
    }
    let segment = value.split('/').rfind(|part| !part.is_empty())?;
    const EXTENSIONS: [&str; 10] = [
        "js", "cjs", "mjs", "jsx", "ts", "cts", "mts", "tsx", "json", "node",
    ];
    let stem = match segment.rsplit_once('.') {
        Some((stem, extension))
            if EXTENSIONS
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known)) =>
        {
            stem
        }
        _ => segment,
    };
    // `.`, `..` and `*` name no file of their own.
    (!matches!(stem, "" | "." | ".." | "*")).then(|| stem.replace('.', ","))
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

mod loader_hooks;
