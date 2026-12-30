use super::*;
use crate::analysis::language::python::owners_tests::extract_owners;

/// Whether the changed `line` of `source`, whose old text is `old`, prints
/// text the owner around it cannot return.
fn unread(source: &str, line: usize, old: &str) -> Result<bool, String> {
    let owners = extract_owners(Path::new("app/tool.py"), source);
    let owner = owners
        .iter()
        .find(|owner| owner.start_line <= line && line <= owner.end_line)
        .ok_or("the source must hold an owner around the changed line")?;
    let text = source
        .lines()
        .nth(line - 1)
        .ok_or("the source must hold the changed line")?;
    Ok(result_cannot_read_print(source, owner, line, text, old))
}

#[test]
fn a_guarded_print_beside_quiet_calls_reaches_no_result() -> Result<(), String> {
    for (case, source, line, old) in [
        (
            "a loop and a branch",
            "def check(names):\n    bad = 0\n    for name in names:\n        if name.endswith(\"x\"):\n            print(f\"Refused {name}\")\n            bad = 1\n    return bad\n",
            5,
            "            print(f\"Rejected {name}\")",
        ),
        (
            "argparse and a file",
            "import argparse\n\n\ndef main(argv):\n    parser = argparse.ArgumentParser()\n    args = parser.parse_args(argv)\n    for name in args.names:\n        with open(name) as handle:\n            if \"KEY\" in handle.read():\n                print(\"found\", name)\n    return 1\n",
            10,
            "                print(\"seen\", name)",
        ),
        (
            "a quiet function of the module",
            "def is_bad(name):\n    return name.endswith(\"x\")\n\n\ndef check(name):\n    if is_bad(name):\n        print(\"bad\")\n    return 1\n",
            7,
            "        print(\"wrong\")",
        ),
    ] {
        assert!(unread(source, line, old)?, "{case}");
    }
    Ok(())
}

#[test]
fn a_print_something_may_read_back_is_not_unread() -> Result<(), String> {
    for (case, source, line, old) in [
        (
            "a foreign object may capture output",
            "from tape import Tape\n\n\ndef check(n):\n    tape = Tape()\n    tape.start()\n    print(\"hello\")\n    return tape.stop()\n",
            7,
            "    print(\"howdy\")",
        ),
        (
            "a module function may start the capture",
            "from tape import Tape\n\n\ndef start():\n    return Tape()\n\n\ndef check(n):\n    tape = start()\n    print(\"hello\")\n    return tape.stop()\n",
            10,
            "    print(\"howdy\")",
        ),
        (
            "a parameter may capture output",
            "def check(tape):\n    tape.start()\n    print(\"hello\")\n    return tape.stop()\n",
            3,
            "    print(\"howdy\")",
        ),
        (
            "a context manager may capture output",
            "def check(tape):\n    with tape:\n        print(\"hello\")\n    return tape.text\n",
            3,
            "        print(\"howdy\")",
        ),
        (
            "the module has its own print",
            "OUT = []\n\n\ndef print(text):\n    OUT.append(text)\n\n\ndef check(n):\n    if n > 0:\n        print(\"hello\")\n    return OUT[-1]\n",
            10,
            "        print(\"howdy\")",
        ),
        (
            "a parameter is named print",
            "def check(n, print):\n    if n > 0:\n        print(\"hello\")\n    return n\n",
            3,
            "        print(\"howdy\")",
        ),
        (
            "the module replaces the stream",
            "import io\nimport sys\n\n\ndef check(n):\n    sys.stdout = out = io.StringIO()\n    print(\"hello\")\n    return out\n",
            7,
            "    print(\"howdy\")",
        ),
        (
            "another value is printed",
            "def check(n):\n    if n > 0:\n        print(n.name())\n    return n\n",
            3,
            "        print(n.label())",
        ),
        (
            "a format spec may raise",
            "def check(n):\n    if n > 0:\n        print(f\"{n:d}\")\n    return n\n",
            3,
            "        print(f\"{n:>3}\")",
        ),
        (
            "a % template may raise",
            "def check(n):\n    if n > 0:\n        print(\"%d\" % n)\n    return n\n",
            3,
            "        print(\"%s\" % n)",
        ),
        (
            "the printing function is nested",
            "def check(n):\n    def show():\n        print(\"hello\")\n    return show\n",
            3,
            "        print(\"howdy\")",
        ),
    ] {
        assert!(!unread(source, line, old)?, "{case}");
    }
    Ok(())
}

#[test]
fn a_call_that_is_not_quiet_reaches_every_caller() {
    // A chain, a cycle and a class, each ending in code not read here. The
    // chain is long enough that one pass per link takes minutes.
    let chain: String = (0..2000)
        .map(|i| format!("def g{i}(n):\n    return g{}(n)\n\n\n", i + 1))
        .collect();
    let source = format!(
        "{chain}def g2000(n):\n    return foreign(n)\n\n\ndef a(n):\n    return b(n)\n\n\ndef b(n):\n    return a(n) + g7(n)\n\n\nclass Outer(Deep):\n    pass\n\n\nclass Deep:\n    def m(self):\n        return b(1)\n\n\ndef even(n):\n    return n == 0 or odd(n - 1)\n\n\ndef odd(n):\n    return n != 0 and even(n - 1)\n\n\ndef twice(n):\n    return n\n\n\ndef twice(n):\n    return g1(n)\n"
    );
    let mut quiet: Vec<String> = Definitions::of(&source).quiet.into_iter().collect();
    quiet.sort();
    assert_eq!(quiet, ["even", "odd"]);
}
