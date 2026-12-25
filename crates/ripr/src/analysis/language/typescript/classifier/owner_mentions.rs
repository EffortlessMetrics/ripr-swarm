//! Which test code names the owner without ripr reading what it checks.
//!
//! A reading that withdraws credit judges the assertions ripr extracted. An
//! owner call it did not extract (`const verify = expect;
//! verify(owner("x"))`, a registration under another name, a runner script)
//! may be the check that notices the edit, so its presence keeps the credit.

use std::collections::HashMap;

use super::{
    Path, PathBuf, TypeScriptOwner, normalized_path, projected_read::identifier_offsets,
    ts_mask_literals_and_comments,
};

/// Calls that take the owner as a title and run nothing with it.
const TITLE_CALLS: [&str; 3] = ["describe", "suite", "context"];

/// `true` when `source` names the owner in code outside its imports, the
/// observed texts, and values the test holds or returns (`const r = f(1)`,
/// `() => f(1)`), which count only through a check that reads them.
/// `lines` are the 1-based lines of the assertions whose observed text was
/// substituted from a table row or a helper.
pub(super) fn owner_call_left_unread(
    source: &str,
    names: &[&str],
    observed: &[&str],
    lines: &[usize],
) -> bool {
    let code = ts_mask_literals_and_comments(source);
    if code.len() != source.len() {
        return true;
    }
    let imports = import_spans(&code);
    names.iter().any(|name| {
        identifier_offsets(&code, name).into_iter().any(|at| {
            !imports
                .iter()
                .any(|(start, end)| (*start..*end).contains(&at))
                && !within_a_text(source, observed, at)
                && !on_a_line(source, lines, at)
                && !only_holds_the_value(&code, at, at + name.len())
        })
    })
}

/// `true` when the expected side reads a value that the file binds from an
/// owner call (`const want = f(7); expect(f(5)).toBe(want)`): it moves with
/// the edit.
pub(super) fn expected_moves_with_owner(source: &str, names: &[&str], expected: &str) -> bool {
    let code = ts_mask_literals_and_comments(source);
    let expected = ts_mask_literals_and_comments(expected);
    names.iter().any(|name| {
        identifier_offsets(&code, name).into_iter().any(|at| {
            let before = code.get(..at).unwrap_or_default();
            let statement = before
                .rfind([';', '\n'])
                .map_or(before, |end| before.get(end + 1..).unwrap_or_default());
            statement.split_once('=').is_some_and(|(binding, _)| {
                binding
                    .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
                    .filter(|word| !matches!(*word, "" | "const" | "let" | "var" | "export"))
                    .any(|word| !identifier_offsets(&expected, word).is_empty())
            })
        })
    })
}

/// `true` when a test file outside `judged` may run the owner in a way ripr
/// does not relate: it names the owner and loads its module, or it loads a
/// file that discovery leaves out, such as a build of the module.
pub(super) fn another_test_may_run_owner(
    owner: &TypeScriptOwner,
    judged: &[&Path],
    sources: &HashMap<PathBuf, String>,
) -> bool {
    let Some(stem) = owner.file.file_stem().and_then(|stem| stem.to_str()) else {
        return true;
    };
    let judged: Vec<String> = judged.iter().map(|path| normalized_path(path)).collect();
    sources.iter().any(|(path, text)| {
        super::super::discovery::is_test_file(path)
            && *path != owner.file
            && (super::super::returned_literal_pin_guard::loads_an_undiscovered_path(text)
                || !judged.contains(&normalized_path(path))
                    && !identifier_offsets(text, &owner.name).is_empty()
                    && ['\'', '"', '`', '.']
                        .iter()
                        .any(|end| text.contains(&format!("/{stem}{end}"))))
    })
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

fn within_a_text(source: &str, texts: &[&str], at: usize) -> bool {
    texts.iter().any(|text| {
        !text.is_empty()
            && source
                .match_indices(text)
                .any(|(start, _)| (start..start + text.len()).contains(&at))
    })
}

fn on_a_line(source: &str, lines: &[usize], at: usize) -> bool {
    let line = source
        .get(..at)
        .map_or(0, |before| before.matches('\n').count() + 1);
    lines.contains(&line)
}

/// `true` when the mention at `start..end` only names the owner for a later
/// read: an initializer, a returned value, a member of a binding pattern, an
/// object key, a title, or a member of another object.
fn only_holds_the_value(code: &str, start: usize, end: usize) -> bool {
    let (Some(before), Some(after)) = (code.get(..start), code.get(end..)) else {
        return false;
    };
    let mut before = before.trim_end();
    let after = after.trim_start();
    if let Some(receiver) = before.strip_suffix('.') {
        // `parser.parse(..)`: the receiver decides, and a namespace of the
        // owner's module is passed as part of the name.
        let receiver = receiver.trim_end_matches('?');
        before = receiver
            .trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$')
            .trim_end();
    }
    if after.starts_with(':') && before.ends_with(['{', ',']) {
        return true;
    }
    if after.starts_with([',', '}']) && before.ends_with(['{', ',']) {
        return true;
    }
    for keyword in ["await", "typeof"] {
        before = before.strip_suffix(keyword).unwrap_or(before).trim_end();
    }
    if before.ends_with(['=', '?', ':']) || before.ends_with("=>") || before.ends_with("return") {
        return true;
    }
    TITLE_CALLS
        .iter()
        .any(|call| before.ends_with(&format!("{call}(")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unread(code: &str) -> bool {
        let source = format!("import {{ f }} from './m';\n{code}\n");
        owner_call_left_unread(&source, &["f"], &["f(1)"], &[])
    }

    #[test]
    fn an_owner_call_that_no_read_assertion_holds_is_left_unread() {
        for code in [
            "const verify = expect;\nverify(f(2)).toBe(3);",
            "check('neg', () => {\n  expect(f(2)).toBe(3);\n});",
            "f(2).should.equal(3);",
            "[2].map(f).forEach(check);",
        ] {
            assert!(unread(&format!("expect(f(1)).toBe(2);\n{code}")), "{code}");
        }
    }

    #[test]
    fn held_values_imports_and_titles_are_not_checks() {
        for code in [
            "const r = f(2);\nexpect(r).toBe(3);",
            "const run = () => f(2);",
            "function run() { return f(2); }",
            "describe(f, () => {});\n// f(2)\nit('f(2)', () => {});",
            "const { f: g } = other;",
            "const { f } = require('./m');",
        ] {
            assert!(!unread(&format!("expect(f(1)).toBe(2);\n{code}")), "{code}");
        }
        assert!(!owner_call_left_unread(
            "import {\n  e,\n  f,\n} from './m';\nit.each([[1, 2]])('%s', (a, b) => {\n  expect(f(a)).toBe(b);\n});\n",
            &["f"],
            &["f(1)"],
            &[6],
        ));
    }

    #[test]
    fn an_expected_side_bound_from_the_owner_moves_with_it() {
        let moves =
            |source: &str, expected: &str| expected_moves_with_owner(source, &["f"], expected);
        assert!(moves(
            "const want = f(7);\nexpect(f(5)).toBe(want);",
            "want"
        ));
        assert!(moves("const [a, b]: number[] = f(7);", "[b]"));
        assert!(!moves(
            "const want = 5;\nexpect(f(want)).toBe(want);",
            "want"
        ));
        assert!(!moves(
            "const got = f(7);\nexpect(got).toBe('got');",
            "'got'"
        ));
    }

    #[test]
    fn a_test_file_that_loads_the_module_its_own_way_may_run_the_owner() {
        let owner = TypeScriptOwner {
            name: "f".to_string(),
            ..super::super::super::tests::test_owner("f", "src/m.ts")
        };
        let judged = PathBuf::from("tests/m.test.ts");
        for (path, text, expected) in [
            (
                "tests/o.test.ts",
                "const m = await import('../src/m');\nexpect(m['f'](2)).toBe(3);",
                true,
            ),
            (
                "tests/o.test.ts",
                "import { g } from '../src/build/m';",
                true,
            ),
            (
                "tests/o.test.ts",
                "import { f } from '../src/other';",
                false,
            ),
            ("src/wrap.ts", "import { f } from './m';", false),
            ("tests/m.test.ts", "import { f } from '../src/m';", false),
        ] {
            let sources = HashMap::from([(PathBuf::from(path), text.to_string())]);
            assert_eq!(
                another_test_may_run_owner(&owner, &[judged.as_path()], &sources),
                expected,
                "{path}: {text}"
            );
        }
    }
}
