use super::python_restyled_lines;
use std::path::Path;

/// The restyled lines of `new` and of `old`.
fn lines(new: &str, old: &str) -> (Vec<usize>, Vec<usize>) {
    let lines = python_restyled_lines(Path::new("a.py"), new, old);
    (
        lines.new.into_iter().collect(),
        lines.old.into_iter().collect(),
    )
}

fn function(body: &str) -> String {
    let body: String = body.lines().map(|line| format!("    {line}\n")).collect();
    format!("def f(n, x):\n{body}")
}

const SAME: &[(&str, &str)] = &[
    // What a formatter changes.
    ("return 'a' + g(n)", "return \"a\" + g( n )"),
    ("return (n * 2)", "return n * 2"),
    ("return max(n, 2)", "return max(\n    n,\n    2,\n)"),
    ("v = n * 2; return v", "v = n * 2\nreturn v"),
    ("return n + \\\n    2", "return (\n    n\n    + 2\n)"),
    ("return \"ab\" \"cd\"", "return \"abcd\""),
    ("return n + 100000", "return n + 100_000"),
    ("return 0XFF + 1E5", "return 0xFF + 1e5"),
    ("return n # why", "# because\nreturn n"),
    // What a style rule changes.
    ("return u\"a\"", "return \"a\""),
    ("return not n in x", "return n not in x"),
    ("return not (n is x)", "return n is not x"),
    ("if n:\n    return None\ng()", "if n:\n    return\ng()"),
    ("g()\npass", "g()"),
    (
        "if n:\n    return 1\nelse:\n    return 2",
        "if n:\n    return 1\nreturn 2",
    ),
    (
        "if n:\n    raise x\nelif x:\n    return 1\nreturn 2",
        "if n:\n    raise x\nif x:\n    return 1\nreturn 2",
    ),
    (
        "if n:\n    if x and g():\n        return 1\nreturn 2",
        "if n and x and g():\n    return 1\nreturn 2",
    ),
];

const DIFFERENT: &[(&str, &str)] = &[
    ("return 'a'", "return b'a'"),
    ("return 1", "return 1.0"),
    ("return True", "return 1"),
    ("return n,", "return n"),
    ("return not n == x", "return n != x"),
    ("return not n in x in g", "return n not in x in g"),
    ("return f'{n=}'", "return f'{n = }'"),
    ("return (n + x) * 2", "return n + x * 2"),
    ("return n or x and g", "return (n or x) and g"),
    ("if n:\n    g()\nelse:\n    h()", "if n:\n    g()\nh()"),
    (
        "if n:\n    if x:\n        g()\nelse:\n    h()",
        "if n and x:\n    g()\nelse:\n    h()",
    ),
    (
        "if n:\n    if x:\n        g()\n    else:\n        h()",
        "if n and x:\n    g()\nelse:\n    h()",
    ),
    (
        "if n or x:\n    if g:\n        h()",
        "if n or x and g:\n    h()",
    ),
    (
        "for a in n:\n    g()\n    return a",
        "for a in n:\n    g()\nreturn a",
    ),
];

#[test]
fn two_ways_to_write_the_same_name_every_line() {
    for (one, other) in SAME {
        for (new, old) in [(one, other), (other, one)] {
            let (new, old) = (function(new), function(old));
            let (new_lines, old_lines) = lines(&new, &old);
            assert_eq!(new_lines.first(), Some(&1), "{new}\n{old}");
            // A comment or a `pass` on its own line is no statement.
            let code = |text: &str| {
                text.lines()
                    .enumerate()
                    .filter(|(_, line)| !matches!(line.trim(), "pass" | "# because" | "else:"))
                    .map(|(at, _)| at + 1)
                    .collect::<Vec<_>>()
            };
            for (named, text) in [(new_lines, &new), (old_lines, &old)] {
                let missing: Vec<usize> = code(text)
                    .into_iter()
                    .filter(|line| !named.contains(line))
                    .collect();
                assert_eq!(missing, Vec::<usize>::new(), "{new}\n{old}");
            }
        }
    }
}

#[test]
fn a_change_of_meaning_is_not_named() {
    for (one, other) in DIFFERENT {
        for (new, old) in [(one, other), (other, one)] {
            let (new, old) = (function(new), function(old));
            assert!(!lines(&new, &old).0.contains(&1), "{new}\n{old}");
        }
    }
}

#[test]
fn an_edit_beside_a_rewrite_keeps_its_own_line() {
    let old = "import os\n\nA = 'a'\n\ndef f(n):\n    v = 'x'\n    if n > 5:\n        return 'y'\n    return v\n";
    // The limit and an added statement are real, the quotes are not.
    let new = "import os\nimport re\n\nA = \"a\"\n\ndef f(n):\n    v = \"x\"\n    if n > 6:\n        return \"y\"\n    return v\n";
    let (added, removed) = lines(new, old);
    assert_eq!(added, [1, 4, 7, 9, 10]);
    assert_eq!(removed, [1, 3, 6, 8, 9]);

    // Two statements on one line, one of them edited.
    let (added, _) = lines("v = \"a\"; w = 2\n", "v = 'a'; w = 1\n");
    assert_eq!(added, Vec::<usize>::new());

    // A file that does not parse.
    assert_eq!(lines("v = \"a\"\n", "v = 'a'\n)\n"), (vec![], vec![]));
}
