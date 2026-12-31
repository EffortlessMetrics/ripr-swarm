//! Which test code names the owner without ripr reading what it checks.
//!
//! A reading that withdraws credit judges the assertions ripr extracted. An
//! owner call it did not extract (`const verify = expect;
//! verify(owner("x"))`, a registration under another name, a runner script)
//! may be the check that notices the edit, so its presence keeps the credit.

use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

use super::{
    Path, PathBuf, TsAliasMap, TypeScriptOwner, is_ident_byte, normalized_path,
    ts_mask_keeping_byte_offsets,
};

mod callers;
mod printed;
pub(in super::super) use callers::CallerText;

/// Calls that take the owner as a title and run nothing with it.
const TITLE_CALLS: [&str; 3] = ["describe", "suite", "context"];

/// The packages whose `it.skip(..)` runs nothing.
const RUNNERS: &str = "vitest @jest/globals mocha node:test bun:test ava @playwright/test";

/// Calls that run a function and drop what it returns.
const RUNNER_CALLS: [&str; 8] = [
    "it",
    "test",
    "beforeEach",
    "beforeAll",
    "before",
    "afterEach",
    "afterAll",
    "after",
];

/// The place of one observed expression that ripr judges.
pub(super) struct Read<'a> {
    pub(super) text: &'a str,
    /// Where it is written. `None` when a table row or a helper filled it in.
    pub(super) start: Option<usize>,
    /// 1-based line of its assertion.
    pub(super) line: usize,
    /// An initializer that was read to the end: whatever it does with the
    /// owner's result is in the value of the name that holds it.
    pub(super) held: bool,
}

/// `source` with literals and comments masked and every byte in its place.
/// `identifier_offsets` takes a non-ASCII byte for a letter, so a no-break or
/// ideographic space beside a name becomes ASCII spaces of the same width.
fn code_with_ascii_spaces(source: &str) -> String {
    let code = ts_mask_keeping_byte_offsets(source);
    if code.is_ascii() {
        return code;
    }
    let mut spaced = String::with_capacity(code.len());
    for c in code.chars() {
        if !c.is_ascii() && (c.is_whitespace() || c == '\u{feff}') {
            spaced.extend(std::iter::repeat_n(' ', c.len_utf8()));
        } else {
            spaced.push(c);
        }
    }
    spaced
}

/// `source` with the arguments of `it.skip(..)`, `describe.skip(..)`, `xit(..)`
/// and the like turned to spaces: what stands there never runs. The text stays
/// as it is where the file gives such a word a meaning of its own.
fn without_skipped_tests(source: &str) -> Cow<'_, str> {
    const SKIPPED: &str = "it.skip test.skip test.fixme specify.skip describe.skip suite.skip \
        context.skip test.describe.skip test.describe.fixme xit xtest xdescribe xcontext";
    let calls = || SKIPPED.split_whitespace();
    if !calls().any(|call| source.contains(call)) {
        return Cow::Borrowed(source);
    }
    let code = code_with_ascii_spaces(source);
    if code.len() != source.len() {
        return Cow::Borrowed(source);
    }
    let imports = import_spans(&code);
    let mut skipped: Vec<Range<usize>> = Vec::new();
    for call in calls() {
        let runner = call.split('.').next().unwrap_or(call);
        let is_its_own = identifier_offsets(&code, runner).into_iter().any(|at| {
            let before = code.get(..at).unwrap_or_default().trim_end();
            let after = code.get(at + runner.len()..).unwrap_or_default();
            let after = after.trim_start();
            ["const", "let", "var", "function", " as"]
                .iter()
                .any(|word| before.ends_with(word))
                || after.starts_with('=') && !after.starts_with("==")
                // `import { xit } from "./helpers"`: `it` is imported as a rule.
                || call == runner && !after.starts_with('(')
        }) || imports.iter().any(|&(start, end)| {
            // `import { it } from "./helpers"`
            let takes = |text: &str| !identifier_offsets(text, runner).is_empty();
            code.get(start..end).is_some_and(takes)
                && !source.get(start..end).is_some_and(|import| {
                    import
                        .split(['"', '\''])
                        .any(|from| RUNNERS.split(' ').any(|name| name == from))
                })
        });
        if is_its_own {
            continue;
        }
        for at in identifier_offsets(&code, runner) {
            let is_member = code.get(..at).is_some_and(|text| text.ends_with('.'));
            let open = at + call.len();
            if is_member || !code.get(at..).is_some_and(|text| text.starts_with(call)) {
                continue;
            }
            // `it.skip.each(..)` and `it.skipIf(..)` are not read.
            if let Some(rest) = code
                .get(open..)
                .filter(|text| text.starts_with('('))
                .and_then(after_brackets)
            {
                skipped.push(open + 1..code.len() - rest.len() - 1);
            }
        }
    }
    if skipped.is_empty() {
        return Cow::Borrowed(source);
    }
    skipped.sort_unstable_by_key(|span| span.start);
    let mut kept = String::with_capacity(source.len());
    let mut from = 0;
    for span in skipped {
        // A skipped test inside a skipped suite is gone already.
        if span.start < from {
            continue;
        }
        kept.push_str(source.get(from..span.start).unwrap_or_default());
        let gone = source.get(span.clone()).unwrap_or_default();
        kept.extend(
            gone.bytes()
                .map(|byte| if byte == b'\n' { '\n' } else { ' ' }),
        );
        from = span.end;
    }
    kept.push_str(source.get(from..).unwrap_or_default());
    Cow::Owned(kept)
}

/// `true` when `source` names the owner in code that may be a check ripr does
/// not judge. Not such a check: an import, a mention inside one of `reads`,
/// a call that only prints (`console.log(r)`), and a value the test holds
/// (`const r = f(1)`, `const run = () => f(1)`) when every use of the name that
/// holds it is inside one of `reads`.
pub(super) fn owner_call_left_unread(
    source: &str,
    owner_name: &str,
    names: &[&str],
    reads: &[Read<'_>],
) -> bool {
    let source = &*without_skipped_tests(source);
    let code = code_with_ascii_spaces(source);
    if code.len() != source.len() {
        return true;
    }
    let imports = import_spans(&code);
    let mut read = read_spans(source, reads);
    read.extend(printed::printing_calls(&code));
    let read = merged(read);
    let initializers: Vec<Range<usize>> = reads
        .iter()
        .filter(|read| read.held)
        .filter_map(|read| Some(read.start?..read.start? + read.text.len()))
        .collect();
    let known = Known {
        read: &read,
        initializers: &initializers,
    };
    // One file repeats the owner's name once for each of its assertions.
    distinct(names).into_iter().any(|name| {
        identifier_offsets(&code, name).into_iter().any(|at| {
            let end = at.saturating_add(name.len());
            !imports
                .iter()
                .any(|(start, end)| (*start..*end).contains(&at))
                && !within_a_span(&read, at)
                && match held(&code, at, end) {
                    Held::Nowhere
                        if name != owner_name && is_dropped_statement_call(&code, at, end) =>
                    {
                        false
                    }
                    Held::Dropped => false,
                    Held::Nowhere => known
                        .holder(&code, at)
                        .is_none_or(|holder| holder.is_used_outside(&code, &known, 0)),
                    holder => holder.is_used_outside(&code, &known, 0),
                }
        })
    })
}

/// What `statement` writes before its first assignment. The `=` of `=>`,
/// `===` and `<=` assigns nothing.
fn before_assignment(statement: &str) -> Option<&str> {
    let bytes = statement.as_bytes();
    let at = bytes.iter().enumerate().position(|(at, byte)| {
        let before = at.checked_sub(1).and_then(|at| bytes.get(at));
        *byte == b'='
            && !matches!(bytes.get(at + 1), Some(b'=' | b'>'))
            && !matches!(before, Some(b'=' | b'!' | b'<' | b'>'))
    })?;
    statement.get(..at)
}

/// `true` when one of the `expected` sides reads a value that the file binds
/// from an owner call (`const want = f(7); expect(f(5)).toBe(want)`): it
/// moves with the edit.
pub(super) fn expected_moves_with_owner(source: &str, names: &[&str], expected: &[&str]) -> bool {
    let code = code_with_ascii_spaces(source);
    let mut bound: BTreeSet<&str> = BTreeSet::new();
    for name in distinct(names) {
        for at in identifier_offsets(&code, name) {
            let before = code.get(..at).unwrap_or_default();
            let statement = before
                .rfind([';', '\n'])
                .map_or(before, |end| before.get(end + 1..).unwrap_or_default());
            if let Some(binding) = before_assignment(statement) {
                bound.extend(
                    binding
                        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
                        .filter(|word| !matches!(*word, "" | "const" | "let" | "var" | "export")),
                );
            }
        }
    }
    !bound.is_empty()
        && distinct(expected).into_iter().any(|text| {
            let text = code_with_ascii_spaces(text);
            bound
                .iter()
                .any(|word| !identifier_offsets(&text, word).is_empty())
        })
}

/// `true` when a test may run the owner in a way ripr does not judge. A test
/// file outside `judged` does when it loads the owner's module, or a file
/// that hands the owner on or calls it, and names what that file gives it; or
/// when it loads a file that discovery leaves out, such as a build of the
/// module. A judged file does when it uses such a name outside its `reads`.
pub(super) fn another_test_may_run_owner(
    owner: &TypeScriptOwner,
    judged: &[(&Path, Vec<Read<'_>>)],
    sources: &HashMap<PathBuf, String>,
    alias_map: Option<&TsAliasMap>,
) -> bool {
    let Some(handed) = callers::HandedOn::read(owner, sources, alias_map) else {
        return true;
    };
    let judged: Vec<(String, &[Read<'_>])> = judged
        .iter()
        .map(|(path, reads)| (normalized_path(path), reads.as_slice()))
        .collect();
    let by_name = runs_only_by_name(owner, sources);
    sources.iter().any(|(path, text)| {
        let is_types_only = [".spec-d.", ".test-d."]
            .iter()
            .any(|kind| path.to_string_lossy().contains(kind));
        if is_types_only || !super::super::discovery::is_test_file(path) || *path == owner.file {
            return false;
        }
        let text = without_skipped_tests(text);
        let has_skipped = matches!(text, Cow::Owned(_));
        let text = &*text;
        let loads_unread =
            super::super::returned_literal_pin_guard::loads_an_undiscovered_path(text)
                || loads_a_worked_out_path(text);
        if loads_unread
            && (handed.may_name_a_user(path, text) || takes_an_unknown_name(path, text, sources))
            || loads_a_component(text)
        {
            return true;
        }
        if by_name && identifier_offsets(&code_with_ascii_spaces(text), &owner.name).is_empty() {
            return false;
        }
        let given = handed.given_to(path, text);
        let path = normalized_path(path);
        let reads = judged.iter().find(|(judged, _)| *judged == path);
        match given {
            callers::Given::Unread => true,
            callers::Given::Names(names) => match reads {
                None => {
                    !names.is_empty()
                        && !(has_skipped && only_imports(text, &names))
                        && !(handed.callers_only_compute() && only_runs(text, &names))
                        && !replaces_module(owner, &path, text, sources, handed.a_caller_requires())
                }
                Some((_, reads)) if by_name => {
                    owner_call_left_unread(text, &owner.name, &[&owner.name], reads)
                }
                Some((_, reads)) => {
                    let names: Vec<&str> = names.iter().map(String::as_str).collect();
                    owner_call_left_unread(text, &owner.name, &names, reads)
                }
            },
        }
    })
}

/// Whether a test that runs the owner names it: a test that only makes an
/// object of the class runs no other member. The language calls a few by
/// itself, a helper beside the tests may call it for them, and `box[member]()`
/// may call any of them.
pub(super) fn runs_only_by_name(
    owner: &TypeScriptOwner,
    sources: &HashMap<PathBuf, String>,
) -> bool {
    const CALLED_BY_THE_LANGUAGE: [&str; 6] = [
        "constructor",
        "toString",
        "valueOf",
        "toJSON",
        "then",
        "next",
    ];
    let is_helper = |path: &Path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        super::super::discovery::is_test_file(path)
            && ![".test.", ".spec."].iter().any(|kind| name.contains(kind))
    };
    let Some(class) = &owner.class_name else {
        return false;
    };
    !CALLED_BY_THE_LANGUAGE.contains(&owner.name.as_str())
        && !sources.iter().any(|(path, text)| {
            text.contains(&owner.name)
                && is_helper(path)
                && !identifier_offsets(&code_with_ascii_spaces(text), &owner.name).is_empty()
        })
        && !sources.iter().any(|(path, text)| {
            text.contains(class.as_str())
                && super::super::discovery::is_test_file(path)
                && calls_a_computed_member(text)
        })
}

/// Whether `text` calls a member whose name it works out: `box[member](3)`.
fn calls_a_computed_member(text: &str) -> bool {
    ["](", "]?.("].iter().any(|call| {
        text.match_indices(call).any(|(end, _)| {
            let mut depth = 0usize;
            let before = text.get(..end).unwrap_or_default();
            let start = before.rfind(|c: char| {
                match c {
                    ']' => depth += 1,
                    '[' if depth == 0 => return true,
                    '[' => depth -= 1,
                    _ => {}
                }
                false
            });
            start.is_some_and(|start| {
                let key = before.get(start + 1..).unwrap_or_default().trim();
                let is_read = before.get(..start).is_some_and(|object| {
                    object.ends_with(|c: char| {
                        c.is_alphanumeric() || matches!(c, '_' | '$' | ')' | ']' | '.' | '!')
                    })
                });
                let is_written_out = key.parse::<usize>().is_ok()
                    || (key.starts_with(['"', '\'']) && key.ends_with(['"', '\'']));
                is_read && !is_written_out
            })
        })
    })
}

/// Where `code` names a member `name` of an array, a `Map` or a `Set` that a
/// field holds (`this.items.push(n)`). A file without types tells nothing.
pub(super) fn built_in_members(path: &Path, code: &str, name: &str) -> Vec<usize> {
    let is_typed = path
        .extension()
        .is_some_and(|kind| kind.to_string_lossy().contains("ts"));
    if !is_typed {
        return Vec::new();
    }
    let mut found = identifier_offsets(code, name);
    found.retain(|at| belongs_to_a_built_in(code, *at));
    found
}

/// Whether the name at `at` is a member of `this.<field>`, and every
/// declaration of `field` in `code` makes it an array, a `Map` or a `Set`.
fn belongs_to_a_built_in(code: &str, at: usize) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    let Some(object) = code.get(..at).and_then(|before| before.strip_suffix('.')) else {
        return false;
    };
    let object = object.strip_suffix('?').unwrap_or(object);
    let field = object
        .rfind(|c: char| !is_word(c))
        .map_or(object, |end| object.get(end + 1..).unwrap_or_default());
    let holder = object.strip_suffix(field).unwrap_or_default();
    if field.is_empty()
        || !(holder.ends_with("this.") || holder.ends_with("this.#"))
        || ["class Map", "class Set", "class Array"]
            .iter()
            .any(|own| code.contains(own))
    {
        return false;
    }
    let mut declared = false;
    for start in identifier_offsets(code, field) {
        if code
            .get(..start)
            .is_some_and(|before| before.ends_with('.') || before.ends_with(".#"))
        {
            continue;
        }
        let after = code.get(start + field.len()..).unwrap_or_default();
        let after = after.trim_start_matches(['?', '!']).trim_start();
        let is_built_in = if let Some(kind) = after.strip_prefix(':') {
            let end = kind.find(['=', ';', '\n', ')']).unwrap_or(kind.len());
            let kind = kind.get(..end).unwrap_or_default().trim();
            kind.ends_with("[]") && !kind.contains('|')
                || ["Map<", "Set<", "Array<", "WeakMap<", "WeakSet<"]
                    .iter()
                    .any(|name| kind.starts_with(name) && kind.ends_with('>'))
        } else if let Some(value) = after.strip_prefix('=') {
            let value = value.trim_start();
            [
                "[",
                "new Map",
                "new Set",
                "new Array",
                "new WeakMap",
                "new WeakSet",
            ]
            .iter()
            .any(|made| value.starts_with(made))
        } else {
            false
        };
        if !is_built_in {
            return false;
        }
        declared = true;
    }
    declared
}

/// Whether the test `body`, from its `it(` on, calls nothing but `owner` and
/// assertions, and does nothing with what `owner` returns: it drops the value,
/// gives it to a name that is read nowhere, or asks for it in an `if`.
pub(super) fn calls_only_the_owner(body: &str, owner: &str) -> bool {
    let code = code_with_ascii_spaces(body);
    // A tagged template is a call, and so is `new Check`. `last++` hands on.
    if body.contains('`')
        || ["++", "--"].iter().any(|text| code.contains(text))
        || !identifier_offsets(&code, "new").is_empty()
    {
        return false;
    }
    let assigns_outside = code.split([';', '\n', '{', '}']).any(|statement| {
        plain_assignment(statement).is_some()
            && !["const ", "let ", "var "]
                .iter()
                .any(|keyword| statement.trim_start().starts_with(keyword))
    });
    let is_dropped = |at: usize| {
        let after = code.get(at + owner.len()..);
        let (Some(before), Some(after)) =
            (code.get(..at), after.filter(|after| after.starts_with('(')))
        else {
            return false;
        };
        let before = before.trim_end();
        let before = before.strip_suffix("await").unwrap_or(before).trim_end();
        if let Some(condition) = before.strip_suffix('(') {
            // `if (f(3) !== 6) {`
            return callers::last_word(condition.trim_end()) == "if"
                && after_brackets(after)
                    .is_some_and(|rest| rest.trim_start().starts_with(['=', '!', '<', '>', ')']));
        }
        if let Some(target) = before.strip_suffix('=') {
            // `const r: number = f(3)` is not read.
            let target = target.trim_end();
            let name = callers::last_word(target);
            let keyword = target.strip_suffix(name).unwrap_or(target).trim_end();
            return !name.is_empty()
                && matches!(callers::last_word(keyword), "const" | "let" | "var")
                && identifier_offsets(&code, name).len() == 1
                && ends_its_expression(after);
        }
        ends_its_expression(after)
            && (before.ends_with(['{', '}', ';'])
                || before.ends_with(')')
                    && code
                        .get(before.len()..at)
                        .is_some_and(|gap| gap.contains('\n')))
    };
    !assigns_outside
        && identifier_offsets(&code, owner).into_iter().all(is_dropped)
        && code.match_indices('(').skip(1).all(|(at, _)| {
            let before = code.get(..at).unwrap_or_default().trim_end();
            let word = callers::last_word(before);
            let head = before.strip_suffix(word).unwrap_or(before);
            match head.strip_suffix('.') {
                // `expect(1).toBe(..)`, `expect(1).to.equal(..)`, `assert.is(..)`.
                Some(receiver) => {
                    receiver.ends_with(')')
                        || matches!(callers::last_word(receiver), "to" | "be" | "not" | "assert")
                }
                None if word.is_empty() => !before.ends_with(['>', ')', ']', '!']),
                None => word == owner || matches!(word, "async" | "function" | "if" | "expect"),
            }
        })
}

/// `source` holds `names` in its imports alone. Only a file whose skipped tests
/// were taken out is asked: any other file that loads a name uses it.
fn only_imports(source: &str, names: &BTreeSet<String>) -> bool {
    let code = code_with_ascii_spaces(source);
    let imports = import_spans(&code);
    names.iter().all(|name| {
        identifier_offsets(&code, name).into_iter().all(|at| {
            imports
                .iter()
                .any(|(start, end)| (*start..*end).contains(&at))
        })
    })
}

/// `import G from "./G.vue"`: a component file is never read, and its script
/// may call the owner.
fn loads_a_component(source: &str) -> bool {
    let code = OnceCell::new();
    [".vue", ".svelte", ".astro"].iter().any(|ending| {
        source.match_indices(ending).any(|(at, _)| {
            let after = source.get(at + ending.len()..).unwrap_or_default();
            let before = source.get(..at).unwrap_or_default();
            let before = before
                .rfind(['\'', '"', '`'])
                .and_then(|quote| before.get(..quote))
                .unwrap_or_default()
                .trim_end();
            // `import(/* webpackChunkName: "g" */ "./G.vue")`
            let before = before
                .strip_suffix("*/")
                .and_then(|text| text.rsplit_once("/*"))
                .map_or(before, |(text, _)| text.trim_end());
            let is_loaded = match before.strip_suffix('(') {
                // `vi.importActual<typeof import("./G.vue")>("./G.vue")`
                Some(call) => {
                    let call = call.trim_end();
                    call.ends_with('>')
                        || ["import", "require", "importActual", "requireActual"]
                            .iter()
                            .any(|load| call.ends_with(load))
                }
                None => before.ends_with("from") || before.ends_with("import"),
            };
            // `// import G from "./G.vue"` loads nothing.
            let is_code = || {
                let code = code.get_or_init(|| code_with_ascii_spaces(source));
                code.get(..before.len())
                    .is_none_or(|code| !code.ends_with(' '))
            };
            after.starts_with(['\'', '"', '`', '?']) && is_loaded && is_code()
        })
    })
}

/// `import { g } from "../build/m"`, where no other file that was read says
/// `g`: only the build knows what it calls.
fn takes_an_unknown_name(path: &Path, text: &str, sources: &HashMap<PathBuf, String>) -> bool {
    text.split('{').skip(1).any(|part| {
        let Some((names, rest)) = part.split_once('}') else {
            return false;
        };
        let statement = rest.split([';', '\n']).next().unwrap_or_default();
        let is_loaded = ["from", "="]
            .iter()
            .any(|word| statement.trim_start().starts_with(word));
        is_loaded
            && super::super::returned_literal_pin_guard::loads_an_undiscovered_path(statement)
            && names.split(',').filter_map(first_word).any(|name| {
                !sources.iter().any(|(other, source)| {
                    other != path && !identifier_offsets(source, &name).is_empty()
                })
            })
    })
}

/// `` import(`./${name}`) ``, `require("./" + name)`: a relative load that may
/// be of any file. Data is no code, and a path with no quoted start is not
/// followed.
fn loads_a_worked_out_path(source: &str) -> bool {
    if !source.contains("import(") && !source.contains("require(") {
        return false;
    }
    let code = code_with_ascii_spaces(source);
    ["import(", "require("].iter().any(|call| {
        code.match_indices(call).any(|(at, _)| {
            let argument = source.get(at + call.len()..).unwrap_or_default();
            // `import(/* @vite-ignore */ path)`
            let argument = argument.trim_start();
            let argument = argument
                .strip_prefix("/*")
                .and_then(|text| text.split_once("*/"))
                .map_or(argument, |(_, rest)| rest.trim_start());
            ['\'', '"', '`'].into_iter().any(|quote| {
                argument
                    .strip_prefix(quote)
                    .and_then(|text| text.split_once(quote))
                    .is_some_and(|(path, rest)| {
                        (path.starts_with('.') || path.starts_with("${__dirname}"))
                            && !path.ends_with(".json")
                            && (quote == '`' && path.contains("${")
                                || rest.trim_start().starts_with('+'))
                    })
            })
        })
    })
}

/// `true` when `source` calls `names` only in statements that drop the value
/// (`g(5);`) and holds nothing else that could notice what they did: beside
/// them stand only named imports and the words of a test that names nothing
/// (`expect(1 + 1).toBe(2)`). The reading of tested callers (#21048) leaves
/// such a test out too. A call still notices an error that it throws.
fn only_runs(source: &str, names: &BTreeSet<String>) -> bool {
    const TEST_WORDS: [&str; 11] = [
        "describe", "suite", "it", "test", "expect", "async", "await", "not", "true", "false",
        "null",
    ];
    let code = code_with_ascii_spaces(source);
    let names_something = |text: &str| {
        text.split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
            .any(|word| {
                word.starts_with(|c: char| !c.is_ascii_digit())
                    && !matches!(word, "true" | "false" | "null")
            })
    };
    // The arguments of the call that `after` starts with name nothing:
    // `g(3, (r) => check(r))` hands the value on.
    let is_plain_call = |after: &str| {
        after_brackets(after)
            .and_then(|rest| after.get(..after.len() - rest.len()))
            .is_some_and(|arguments| arguments.starts_with('(') && !names_something(arguments))
    };
    let expects_plainly = identifier_offsets(&code, "expect").into_iter().all(|at| {
        code.get(at + "expect".len()..)
            .is_some_and(|after| !after.starts_with('(') || is_plain_call(after))
    });
    let mut harmless: Vec<Range<usize>> = import_spans(&code)
        .into_iter()
        .map(|(start, end)| start..end)
        .collect();
    // `import "./after"` may add a hook that checks.
    let imports_names = harmless.iter().all(|span| {
        code.get(span.clone())
            .is_some_and(|text| !identifier_offsets(text, "from").is_empty())
    });
    if !expects_plainly || !imports_names {
        return false;
    }
    let imports = harmless.len();
    for name in names {
        for at in identifier_offsets(&code, name) {
            if harmless.iter().any(|span| span.contains(&at)) {
                continue;
            }
            let (Some(before), Some(after)) = (code.get(..at), code.get(at + name.len()..)) else {
                return false;
            };
            let before = before.trim_end();
            let gap = before.strip_suffix("await").unwrap_or(before);
            let before = gap.trim_end();
            // `g(3)` on the line above ends without a semicolon.
            let is_after_call = before.ends_with(')')
                && code
                    .get(before.len()..at)
                    .is_some_and(|gap| gap.contains('\n'));
            let is_statement = (is_after_call || before.ends_with(['{', '}', ';']))
                && is_plain_call(after)
                && ends_its_expression(after);
            match after_brackets(after) {
                Some(rest) if is_statement => harmless.push(at..code.len() - rest.len()),
                _ => return false,
            }
        }
    }
    if harmless.len() == imports {
        return false;
    }
    let mut start = None;
    code.char_indices()
        .chain([(code.len(), ' ')])
        .all(|(at, found)| {
            if found.is_alphanumeric() || matches!(found, '_' | '$') {
                start.get_or_insert(at);
                return true;
            }
            let Some(from) = start.take() else {
                return true;
            };
            let word = code.get(from..at).unwrap_or_default();
            let is_matcher =
                word.starts_with("to") && code.get(..from).is_some_and(|text| text.ends_with('.'));
            is_matcher
                || word.starts_with(|c: char| c.is_ascii_digit())
                || TEST_WORDS.contains(&word)
                || harmless.iter().any(|span| span.contains(&from))
        })
}

/// `true` when every call of `names` in `body` is dropped and each
/// `expect`-style assertion names nothing that could notice them (#21353).
pub(crate) fn entry_calls_only_plain_assertions(body: &str, names: &BTreeSet<String>) -> bool {
    only_runs(body, names)
}

/// `true` when `body` drops the result of a call to one of `names` (`g(5);`).
/// `true` when `body` contains a call of one of `names` (`f(0)`).
pub(crate) fn body_calls_names(body: &str, names: &[&str]) -> bool {
    let code = code_with_ascii_spaces(body);
    names.iter().any(|name| {
        identifier_offsets(&code, name).into_iter().any(|at| {
            code.get(at + name.len()..)
                .is_some_and(|after| after.trim_start().starts_with('('))
        })
    })
}

pub(crate) fn has_dropped_calls_to_names(body: &str, names: &[&str]) -> bool {
    let code = code_with_ascii_spaces(body);
    names.iter().any(|name| {
        identifier_offsets(&code, name).into_iter().any(|at| {
            let end = at.saturating_add(name.len());
            is_dropped_statement_call(&code, at, end)
                || matches!(held(&code, at, end), Held::Dropped)
        })
    })
}

/// `true` when the test file at `path` replaces the module of `owner` for
/// everything it loads: `vi.mock("./m", () => ({ f: () => 1 }))`. A factory
/// that names anything of its own, and a manual mock beside the module, may
/// still run the owner. Vitest leaves what a source file takes by `require`
/// as it is.
fn replaces_module(
    owner: &TypeScriptOwner,
    path: &str,
    source: &str,
    sources: &HashMap<PathBuf, String>,
    a_caller_requires: bool,
) -> bool {
    if [
        "Actual",
        "Original",
        "nmock",
        "resetModules",
        "dontMock",
        "__mocks__",
    ]
    .iter()
    .any(|word| source.contains(word))
    {
        return false;
    }
    let code = code_with_ascii_spaces(source);
    let has_manual_mock = || {
        sources.keys().any(|path| {
            path.file_stem() == owner.file.file_stem()
                && path.iter().any(|part| part == "__mocks__")
        })
    };
    ["vi.mock(", "jest.mock("].iter().any(|call| {
        code.match_indices(call).any(|(at, _)| {
            let at_margin = at == 0 || code.get(..at).is_some_and(|text| text.ends_with('\n'));
            let argument = source
                .get(at + call.len()..)
                .unwrap_or_default()
                .trim_start();
            let Some(quote) = argument.chars().next().filter(|c| matches!(c, '\'' | '"')) else {
                return false;
            };
            let Some((target, rest)) = argument.get(1..).and_then(|text| text.split_once(quote))
            else {
                return false;
            };
            let rest = rest.trim_start();
            let is_whole = match rest.strip_prefix(',') {
                Some(factory) => {
                    let mock = code.get(at + call.len() - 1..).unwrap_or_default();
                    let length = after_brackets(mock).map_or(0, |rest| mock.len() - rest.len());
                    factory.trim_start().starts_with("()")
                        && length > 0
                        && is_made_of_mocks(mock.get(..length).unwrap_or_default())
                }
                None => rest.starts_with(')') && !has_manual_mock(),
            };
            let is_seen = !(a_caller_requires && call.starts_with("vi"));
            at_margin
                && is_whole
                && is_seen
                && callers::leads_to(Path::new(path), target, &owner.file)
        })
    })
}

/// Whether every word of `code` is a key (`{ f: `), a literal or part of the
/// mock library, so nothing of the original comes through it.
fn is_made_of_mocks(code: &str) -> bool {
    const LIBRARY: [&str; 13] = [
        "vi",
        "jest",
        "fn",
        "mockReturnValue",
        "mockResolvedValue",
        "mockImplementation",
        "mockReturnThis",
        "async",
        "return",
        "true",
        "false",
        "null",
        "undefined",
    ];
    // `true ? real : null` is no key.
    if code.contains('?') {
        return false;
    }
    let mut rest = code;
    while let Some(start) = rest.find(|c: char| c.is_alphanumeric() || matches!(c, '_' | '$')) {
        let text = rest.get(start..).unwrap_or_default();
        let Some(word) = first_word(text) else {
            return false;
        };
        rest = text.get(word.len()..).unwrap_or_default();
        let is_key = rest.trim_start().starts_with(':');
        if !is_key
            && !word.starts_with(|c: char| c.is_ascii_digit())
            && !LIBRARY.contains(&word.as_str())
        {
            return false;
        }
    }
    true
}

/// The byte offsets of `name` in `code` as a whole identifier.
pub(super) fn identifier_offsets(code: &str, name: &str) -> Vec<usize> {
    let bytes = code.as_bytes();
    code.match_indices(name)
        .map(|(start, _)| start)
        .filter(|&start| {
            let end = start + name.len();
            (start == 0 || !is_ident_byte(bytes[start - 1]))
                && bytes.get(end).is_none_or(|&byte| !is_ident_byte(byte))
        })
        .collect()
}

/// The byte ranges of the import statements of masked `code`.
fn import_spans(code: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut open: Option<usize> = None;
    let mut at = 0;
    for line in code.split_inclusive('\n') {
        let start = *open.get_or_insert(at);
        at += line.len();
        let statement = code.get(start..at).unwrap_or_default().trim();
        let is_import = statement
            .strip_prefix("import")
            .is_some_and(|rest| rest.starts_with([' ', '{', '*', '\n']));
        if !is_import {
            open = None;
        } else if !statement.contains('{') || statement.contains('}') {
            spans.push((start, at));
            open = None;
        }
    }
    spans
}

fn distinct<'a>(texts: &[&'a str]) -> BTreeSet<&'a str> {
    texts.iter().copied().collect()
}

/// The byte ranges of `reads`, in order and with overlaps joined. The same
/// text elsewhere in the file is another expression: a local of that name may
/// hold another value there.
fn read_spans(source: &str, reads: &[Read<'_>]) -> Vec<Range<usize>> {
    let mut lines: Vec<Range<usize>> = Vec::new();
    let mut at = 0;
    for line in source.split_inclusive('\n') {
        lines.push(at..at + line.len());
        at += line.len();
    }
    let found = reads
        .iter()
        .filter(|read| !read.held)
        .filter_map(|read| {
            let line = lines.get(read.line.checked_sub(1)?).cloned();
            let Some(start) = read.start else {
                return line;
            };
            if source.get(start..)?.starts_with(read.text) {
                return Some(start..start + read.text.len());
            }
            // The text names what a local holds, not what is written here.
            let after = lines.partition_point(|line| line.start <= start);
            Some(start..lines.get(after.checked_sub(1)?)?.end)
        })
        .collect();
    merged(found)
}

/// `found` in the order of the text, with those that touch joined.
fn merged(mut found: Vec<Range<usize>>) -> Vec<Range<usize>> {
    found.sort_unstable_by_key(|span| (span.start, span.end));
    let mut spans: Vec<Range<usize>> = Vec::new();
    for span in found {
        match spans.last_mut() {
            Some(last) if span.start <= last.end => last.end = last.end.max(span.end),
            _ => spans.push(span),
        }
    }
    spans
}

fn within_a_span(spans: &[Range<usize>], at: usize) -> bool {
    let after = spans.partition_point(|span| span.start <= at);
    after
        .checked_sub(1)
        .and_then(|last| spans.get(last))
        .is_some_and(|span| span.contains(&at))
}

/// What becomes of the value at a mention of the owner.
enum Held {
    /// It goes somewhere this reader does not follow.
    Nowhere,
    /// Nothing reads it: a title, a type, a key, a value a runner drops.
    Dropped,
    /// One of `names` holds it, inside `scope`.
    By {
        names: Vec<String>,
        scope: Range<usize>,
        /// `v = f(1)` may be a field, read as `it.v`.
        may_be_member: bool,
    },
}

impl Held {
    /// Whether a name that holds the value is used outside what was read.
    fn is_used_outside(&self, code: &str, known: &Known<'_>, depth: usize) -> bool {
        match self {
            Held::Nowhere => true,
            Held::Dropped => false,
            Held::By {
                names,
                scope,
                may_be_member,
            } => names
                .iter()
                .any(|name| used_outside(code, name, scope, *may_be_member, known, depth)),
        }
    }
}

/// What the reading knows of a test file.
struct Known<'s> {
    /// The observed expressions, and the parts that ran.
    read: &'s [Range<usize>],
    /// The initializers read to the end.
    initializers: &'s [Range<usize>],
}

impl Known<'_> {
    /// The name that holds what the initializer around `at` gives. A function
    /// written there has not run, so a mention inside one has no such name.
    fn holder(&self, code: &str, at: usize) -> Option<Held> {
        let around = self.initializers.iter().find(|span| span.contains(&at))?;
        let before: String = code.get(around.start..at)?.split_whitespace().collect();
        if ["=>", "){", "function", "class"]
            .iter()
            .any(|opens| before.contains(opens))
        {
            return None;
        }
        let target = code.get(..around.start)?.trim_end().strip_suffix('=')?;
        Some(held_by_target(code, statement_of(target)))
    }
}

fn held(code: &str, start: usize, end: usize) -> Held {
    let (Some(before), Some(after)) = (code.get(..start), code.get(end..)) else {
        return Held::Nowhere;
    };
    let mut before = before.trim_end();
    let after = after.trim_start();
    if let Some(receiver) = before.strip_suffix('.') {
        // `parser.parse(..)`: the receiver decides, and a namespace of the
        // owner's module is passed as part of the name.
        let receiver = receiver.trim_end_matches('?');
        before = receiver
            .trim_end_matches(
                crate::analysis::language::typescript::related_tests::is_javascript_identifier_char,
            )
            .trim_end();
    }
    if after.starts_with(':') && before.ends_with(['{', ',']) {
        return Held::Dropped;
    }
    // `const { f } = lib` binds a name; `const api = { f }` hands the owner on.
    if after.starts_with([',', '}']) && before.ends_with(['{', ',']) {
        return if in_declared_pattern(before) {
            Held::Dropped
        } else {
            Held::Nowhere
        };
    }
    if TITLE_CALLS.iter().any(|call| {
        before
            .strip_suffix('(')
            .is_some_and(|title| title.ends_with(call))
    }) || before.ends_with("typeof")
    {
        return Held::Dropped;
    }
    if before.ends_with(':') && declares_without_a_value(statement_of(before).1) {
        return Held::Dropped;
    }
    if !is_called(after) {
        // `const g = f`: a later `g(5)` runs the owner under another name.
        return Held::Nowhere;
    }
    if !ends_its_expression(after) {
        // `f(5).then(check)`, `f(5) || fail()`.
        return Held::Nowhere;
    }
    before = before.strip_suffix("await").unwrap_or(before).trim_end();
    // `const cart = new Cart()` runs a method only where `cart` is used.
    before = before.strip_suffix("new").unwrap_or(before).trim_end();
    if let Some(target) = before.strip_suffix('=') {
        return held_by_target(code, statement_of(target));
    }
    if before.ends_with("return") {
        return held_by_function(code, before);
    }
    if !(before.ends_with(['?', ':']) || before.ends_with("=>")) {
        return Held::Nowhere;
    }
    let statement = statement_of(before);
    let head = statement.1;
    if let Some(at) = plain_assignment(head) {
        return held_by_target(code, (statement.0, head.get(..at).unwrap_or_default()));
    }
    if head.trim_start().starts_with("return") {
        return held_by_function(code, before);
    }
    if before
        .strip_suffix("=>")
        .is_some_and(|_| is_runner_callback(head))
    {
        Held::Dropped
    } else {
        Held::Nowhere
    }
}

/// `let cart:` before a type, with no value yet.
fn declares_without_a_value(statement: &str) -> bool {
    let statement = statement.trim_start();
    ["let ", "const ", "var "]
        .iter()
        .any(|keyword| statement.starts_with(keyword))
        && !statement.contains(['=', '{', '('])
}

/// Whether nothing takes the value of the call that `after` starts with, other
/// than a plain member read (`f(5).value`).
fn ends_its_expression(after: &str) -> bool {
    let Some(rest) = after
        .find('(')
        .and_then(|open| after.get(open..))
        .and_then(after_brackets)
    else {
        return false;
    };
    let mut rest = rest;
    loop {
        rest = rest.strip_prefix('!').unwrap_or(rest);
        let Some(member) = rest.strip_prefix("?.").or_else(|| rest.strip_prefix('.')) else {
            break;
        };
        let member = member.trim_start();
        let Some(word) = first_word(member) else {
            return false;
        };
        rest = member.get(word.len()..).unwrap_or_default();
        if rest.starts_with(['(', '<', '`']) {
            return false;
        }
    }
    let line = rest.split('\n').next().unwrap_or_default().trim();
    let next = rest.trim_start();
    if line.is_empty() {
        // The expression may go on below.
        return next.is_empty()
            || next.starts_with(|c: char| {
                c.is_alphanumeric() || matches!(c, '_' | '$' | '}' | ')' | ';' | '@' | '{')
            });
    }
    next.starts_with([';', ')', '}']) || next.starts_with("as ")
}

/// The text after the bracket that closes the one `text` starts with.
fn after_brackets(text: &str) -> Option<&str> {
    let mut depth = 0usize;
    for (at, found) in text.match_indices(['(', ')', '[', ']', '{', '}']) {
        if matches!(found, "(" | "[" | "{") {
            depth += 1;
        } else {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return text.get(at + 1..);
            }
        }
    }
    None
}

/// The start and text of the statement that `before` ends in.
fn statement_of(before: &str) -> (usize, &str) {
    let start = before.rfind([';', '\n']).map_or(0, |at| at + 1);
    (start, before.get(start..).unwrap_or_default())
}

/// The names that the left side of an assignment binds.
fn held_by_target(code: &str, (start, target): (usize, &str)) -> Held {
    // `it("b", () => { r = f(1)`: the target follows the block's brace.
    let inner = target
        .rfind("=>")
        .map(|at| at + 2)
        .or_else(|| target.rfind(") {").map(|at| at + 1))
        .unwrap_or(0);
    let text = target.get(inner..).unwrap_or_default();
    let skipped = text.len()
        - text
            .trim_start_matches(|c: char| c.is_whitespace() || c == '{')
            .len();
    let has_block = inner > 0;
    let (start, text) = if has_block {
        (
            start + inner + skipped,
            text.get(skipped..).unwrap_or_default(),
        )
    } else {
        (start, text)
    };
    let text = text.trim_start();
    let text = text.strip_prefix("export ").unwrap_or(text).trim_start();
    let is_var = text.starts_with("var ");
    let declared = ["const ", "let ", "var "]
        .iter()
        .find_map(|keyword| text.strip_prefix(keyword));
    let pattern = declared
        .unwrap_or(text)
        .trim_start_matches(|c: char| c.is_whitespace() || c == '(');
    let is_pattern = pattern.starts_with(['{', '[']);
    let end = if is_pattern {
        pattern.find(['}', ']']).unwrap_or(pattern.len())
    } else {
        0
    };
    // `const a = 1, r = f(5)` binds the last name, which this reader leaves.
    if pattern.get(end..).is_none_or(|rest| rest.contains(',')) {
        return Held::Nowhere;
    }
    let names: Vec<String> = if is_pattern {
        pattern
            .get(..end)
            .unwrap_or_default()
            .split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
            .filter(|word| !word.is_empty())
            .map(String::from)
            .collect()
    } else {
        first_word(pattern).into_iter().collect()
    };
    if names.is_empty() {
        return Held::Nowhere;
    }
    let scope = if declared.is_some() && !is_var {
        enclosing_block(code, start)
    } else {
        0..code.len()
    };
    Held::By {
        names,
        scope,
        may_be_member: declared.is_none(),
    }
}

/// The name of the function that returns the value at the end of `before`.
fn held_by_function(code: &str, before: &str) -> Held {
    let mut before = before;
    loop {
        let Some(open) = unmatched_open_brace(before) else {
            return Held::Nowhere;
        };
        let head = before.get(..open).unwrap_or_default().trim_end();
        let (start, text) = statement_of(head);
        let text = text.trim_start_matches(|c: char| c.is_whitespace() || c == '}');
        let is_block = [
            "if", "else", "for", "while", "do", "try", "catch", "finally", "switch",
        ]
        .iter()
        .any(|keyword| {
            text.strip_prefix(keyword)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '(', '{']))
        });
        if is_block {
            before = head;
            continue;
        }
        if is_runner_callback(text) {
            return Held::Dropped;
        }
        if let Some((_, named)) = text.rsplit_once("function ") {
            return match first_word(named) {
                Some(name) => Held::By {
                    names: vec![name],
                    scope: enclosing_block(code, start),
                    may_be_member: false,
                },
                None => Held::Nowhere,
            };
        }
        if let Some(at) = plain_assignment(text) {
            let text = text.get(..at).unwrap_or_default();
            return held_by_target(code, (start, text));
        }
        return Held::Nowhere;
    }
}

/// The offset of the first `=` of `text` that assigns.
fn plain_assignment(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    text.match_indices('=').map(|(at, _)| at).find(|&at| {
        !matches!(bytes.get(at + 1), Some(b'=' | b'>'))
            && !matches!(
                at.checked_sub(1).and_then(|at| bytes.get(at)),
                Some(b'=' | b'!' | b'<' | b'>')
            )
    })
}

/// Whether `head` ends in the parameters of a function handed straight to a
/// runner, which drops what it returns: `it("name", async () =>`,
/// `beforeEach(function ()`, `it.each(rows)("name", (a) =>`.
fn is_runner_callback(head: &str) -> bool {
    let head = head.trim();
    let is_runner = first_word(head).is_some_and(|word| {
        RUNNER_CALLS.contains(&word.as_str())
            && head
                .get(word.len()..)
                .is_some_and(|rest| rest.starts_with(['(', '.']))
    });
    let callback = head.strip_suffix("=>").unwrap_or(head).trim_end();
    let callback = match callback.strip_suffix(')') {
        Some(inner) => match inner.rfind('(') {
            // A parameter with brackets of its own is not read.
            Some(open) if !inner.get(open..).is_some_and(|text| text.contains(')')) => {
                inner.get(..open).unwrap_or_default().trim_end()
            }
            _ => return false,
        },
        None => callback
            .trim_end_matches(|c: char| c.is_alphanumeric() || matches!(c, '_' | '$'))
            .trim_end(),
    };
    let callback = callback
        .strip_suffix("function")
        .unwrap_or(callback)
        .trim_end();
    let callback = callback
        .strip_suffix("async")
        .unwrap_or(callback)
        .trim_end();
    let depth = callback
        .matches('(')
        .count()
        .checked_sub(callback.matches(')').count());
    is_runner && callback.ends_with(['(', ',']) && depth == Some(1)
}

fn unmatched_open_brace(before: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (at, found) in before.rmatch_indices(['{', '}']) {
        if found == "}" {
            depth += 1;
        } else if depth > 0 {
            depth -= 1;
        } else {
            return Some(at);
        }
    }
    None
}

/// The innermost braces around `at`, or the whole file.
fn enclosing_block(code: &str, at: usize) -> Range<usize> {
    let Some(open) = unmatched_open_brace(code.get(..at).unwrap_or_default()) else {
        return 0..code.len();
    };
    let mut depth = 0usize;
    let after = code.get(open + 1..).unwrap_or_default();
    for (offset, found) in after.match_indices(['{', '}']) {
        if found == "{" {
            depth += 1;
        } else if depth > 0 {
            depth -= 1;
        } else {
            return open..open + 1 + offset;
        }
    }
    open..code.len()
}

/// Whether `name` is used inside `scope` other than where it is bound, and
/// outside every judged expression.
fn used_outside(
    code: &str,
    name: &str,
    scope: &Range<usize>,
    may_be_member: bool,
    known: &Known<'_>,
    depth: usize,
) -> bool {
    identifier_offsets(code.get(scope.clone()).unwrap_or_default(), name)
        .into_iter()
        .map(|at| scope.start + at)
        .any(|at| {
            let before = code.get(..at).unwrap_or_default().trim_end();
            let after = code.get(at + name.len()..).unwrap_or_default().trim_start();
            let is_bound = ["const", "let", "var", "function"]
                .iter()
                .any(|keyword| before.ends_with(keyword))
                || after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>")
                || after.starts_with([',', '}', ']']) && in_declared_pattern(before);
            // `state.r` is another name; `...r` reads this one.
            let is_member = !may_be_member && before.ends_with('.') && !before.ends_with("...");
            !is_bound
                && !is_member
                && !within_a_span(known.read, at)
                // `const text = r.join()`: then the uses of `text` count.
                && (depth > 8
                    || known
                        .holder(code, at)
                        .is_none_or(|holder| holder.is_used_outside(code, known, depth + 1)))
        })
}

/// Whether `before` ends where a top-level expression statement may start.
fn call_starts_expression_statement(before: &str) -> bool {
    let before = before.trim_end();
    before.is_empty() || before.ends_with(['{', ';', '}'])
}

/// Bare `g(5);` or `await g(5);` in a block (#21353), without changing
/// [`held`] for hook/setup paths that [`owner_call_left_unread`] still reads.
fn is_dropped_statement_call(code: &str, start: usize, end: usize) -> bool {
    let (Some(before), Some(after)) = (code.get(..start), code.get(end..)) else {
        return false;
    };
    let mut before = before.trim_end();
    before = before.strip_suffix("await").unwrap_or(before).trim_end();
    let after = after.trim_start();
    is_called(after) && ends_its_expression(after) && call_starts_expression_statement(before)
}

/// Whether the text after a name calls it: `(..)` or `<T>(..)`.
fn is_called(after: &str) -> bool {
    after.starts_with('(')
        || after.strip_prefix('<').is_some_and(|types| {
            types
                .split_once('>')
                .is_some_and(|(_, rest)| rest.trim_start().starts_with('('))
        })
}

/// Whether `before` ends inside the braces of `const { ..`.
fn in_declared_pattern(before: &str) -> bool {
    let mut depth = 0usize;
    for (at, found) in before.rmatch_indices(['{', '}']) {
        if found == "}" {
            depth += 1;
        } else if depth > 0 {
            depth -= 1;
        } else {
            let head = before.get(..at).unwrap_or_default().trim_end();
            return ["const", "let", "var"]
                .iter()
                .any(|keyword| head.ends_with(keyword));
        }
    }
    false
}

/// How an import path can end when it loads `file`: `m`, and for an index
/// file also its directory, `.` and `..`.
fn module_stems(file: &Path) -> Vec<String> {
    let Some(stem) = file.file_stem().and_then(|stem| stem.to_str()) else {
        return Vec::new();
    };
    let mut stems = vec![stem.to_string()];
    if stem == "index" {
        stems.extend([".".to_string(), "..".to_string()]);
        let directory = file.parent().and_then(Path::file_name);
        stems.extend(directory.and_then(|name| name.to_str()).map(String::from));
    }
    stems
}

fn first_word(text: &str) -> Option<String> {
    let word: String = text
        .trim_start()
        .chars()
        .take_while(|&c| c.is_alphanumeric() || matches!(c, '_' | '$'))
        .collect();
    (!word.is_empty()).then_some(word)
}

/// The names other than its own under which a test of the owner's module can
/// run it.
pub(super) fn other_names_of_owner(owner: &TypeScriptOwner, source: &str) -> Vec<String> {
    callers::names_in_module(owner, source)
}

#[cfg(test)]
mod tests;
