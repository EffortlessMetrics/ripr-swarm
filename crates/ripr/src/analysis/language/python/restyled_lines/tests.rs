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
    // What `pyupgrade` changes.
    ("return 'a{}b'.format(n)", "return f'a{n}b'"),
    ("return '{}'.format(g(n))", "return f'{g(n)}'"),
    ("return '{1}-{0}'.format(n, x)", "return f'{x}-{n}'"),
    ("return '{a}{{}}{a}'.format(a=n)", "return f'{n}{{}}{n}'"),
    ("return '{0.a.b!r:>4}'.format(n)", "return f'{n.a.b!r:>4}'"),
    ("return 'x{:02}'.format(n)", "return f'x{n:02}'"),
    ("return '{}/{}'.format(g(n), x.a)", "return f'{g(n)}/{x.a}'"),
    ("return f'a' 'b'", "return 'ab'"),
    ("return f'{n}' f'{x}'", "return '{}{}'.format(n, x)"),
    (
        "try:\n    g()\nexcept (IOError, OSError, x):\n    h()",
        "try:\n    g()\nexcept (OSError, x):\n    h()",
    ),
    (
        "try:\n    g()\nexcept (EnvironmentError, IOError):\n    h()",
        "try:\n    g()\nexcept OSError:\n    h()",
    ),
];

const DIFFERENT: &[(&str, &str)] = &[
    ("return '{}'.format(n)", "return f'{x}'"),
    ("return '{}'.format(n)", "return f'{n!r}'"),
    ("return '{}'.format(n)", "return f'{n} '"),
    ("return '{:2}'.format(n)", "return f'{n:3}'"),
    ("return '{}{}'.format(n, x)", "return f'{x}{n}'"),
    ("return '{{}}'.format(n)", "return f'{n}'"),
    ("return '%s' % n", "return f'{n}'"),
    ("return b'{}'.format(n)", "return f'{n}'"),
    ("return '{}'.format(*n)", "return f'{n}'"),
    ("return '{}'.format(n, x)", "return f'{n}'"),
    ("return '{0}{}'.format(n)", "return f'{n}{n}'"),
    (
        "return '{} {}'.format(x, x.pop())",
        "return f'{x} {x.pop()}'",
    ),
    ("return '{0}{0}'.format(g(n))", "return f'{g(n)}{g(n)}'"),
    ("return '{a[b]}'.format(a=n)", "return f'{n[b]}'"),
    ("f'doc'\nreturn n", "'doc'\nreturn n"),
    (
        "try:\n    g()\nexcept IOError:\n    h()",
        "try:\n    g()\nexcept ValueError:\n    h()",
    ),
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

#[test]
fn a_class_written_the_old_way_is_the_same_class() {
    let old =
        "class C(object):\n    def f(self, a):\n        super(C, self).f(a)\n        return a\n";
    let new = "class C:\n    def f(self, a):\n        super().f(a)\n        return a\n";
    assert_eq!(lines(new, old), (vec![1, 2, 3, 4], vec![1, 2, 3, 4]));
    // Another class, another object, another function, a class that is not the
    // one the name holds, and names that are not the builtins.
    for (written, plain) in [
        ("super(B, self).f(a)", "super().f(a)"),
        ("super(C, a).f(a)", "super().f(a)"),
        ("g(lambda: super(C, self).f(a))", "g(lambda: super().f(a))"),
        ("self = a; super(C, self).f(a)", "self = a; super().f(a)"),
    ] {
        let old = old.replace("super(C, self).f(a)", written);
        let new = new.replace("super().f(a)", plain);
        assert!(!lines(&new, &old).0.contains(&3), "{new}\n{old}");
    }
    for around in [
        "from m import *\n",
        "from m import super, object\n",
        "def object(super): pass\n",
    ] {
        let (new, old) = (format!("{around}{new}"), format!("{around}{old}"));
        let named = lines(&new, &old).0;
        assert!(!named.contains(&2) && !named.contains(&4), "{new}\n{old}");
    }
    for around in ["C = g(C)\n", "class C: pass\n"] {
        let (new, old) = (format!("{new}{around}"), format!("{old}{around}"));
        assert!(!lines(&new, &old).0.contains(&3), "{new}\n{old}");
    }
    let (new, old) = (format!("@g\n{new}"), format!("@g\n{old}"));
    assert!(!lines(&new, &old).0.contains(&4), "{new}\n{old}");
}
