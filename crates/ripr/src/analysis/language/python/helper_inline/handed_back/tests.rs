#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::super::super::source_facts::parse_module_result;
use super::write_out;
use rustpython_parser::ast::Mod;
use std::path::Path;

/// What `test_total` spells for `line` beside `helper`, `None` when nothing is
/// written out.
fn written(helper: &str, line: &str) -> Result<Option<String>, String> {
    let source = format!(
        "from core import Box, total\n\n\n{helper}\n\n\ndef test_total(size, client):\n    {line}\n"
    );
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("tests/test_core.py"), &source)
    else {
        return Err(format!("the module parses: {source}"));
    };
    let Some(text) = write_out(&source, &module.body) else {
        return Ok(None);
    };
    assert_eq!(text.lines().count(), source.lines().count(), "{source}");
    let (_, body) = text
        .split_once("client):\n")
        .ok_or("the test keeps its first line")?;
    Ok(Some(body.trim().to_string()))
}

const RUN: &str = "def run(size):\n    return total(size)";

#[test]
fn a_helper_that_hands_one_call_back_reads_as_that_call() -> Result<(), String> {
    for (helper, line, expected) in [
        (RUN, "assert run(3) == 0", "assert total(3) == 0"),
        (RUN, "assert run(size=3) == 0", "assert total(3) == 0"),
        (RUN, "got = run(size)", "got = total(size)"),
        (
            RUN,
            "assert run(size + 1) == 0",
            "assert total(size + 1) == 0",
        ),
        (
            RUN,
            "assert run(run(3)) == 0",
            "assert total(total(3)) == 0",
        ),
        (
            "def run(size):\n    \"\"\"Runs it.\"\"\"\n    got = total(size)\n    return got",
            "assert run(3) == 0",
            "assert total(3) == 0",
        ),
        (
            "def run(size=3):\n    return total(size)",
            "assert run() == 0",
            "assert total(3) == 0",
        ),
        (
            "def run():\n    return total(3)",
            "assert run() == 0",
            "assert total(3) == 0",
        ),
        (
            "def run(*, size):\n    return total(size=size)",
            "assert run(size=3) == 0",
            "assert total(size=3) == 0",
        ),
        (
            "def run(n):\n    box = Box(n)\n    return box.left(n)",
            "assert run(3) == 0",
            "assert Box(3).left(3) == 0",
        ),
        (
            "def run(n):\n    return total(-n)",
            "assert run(size + 1) == 0",
            "assert total(-(size + 1)) == 0",
        ),
        (
            "def run(a, b):\n    return total(b, a)",
            "assert run(1, (2, 3)) == 0",
            "assert total((2, 3), 1) == 0",
        ),
        (
            "def outer(n):\n    return run(n)\n\n\ndef run(size):\n    return total(size)",
            "assert outer(3) == 0",
            "assert total(3) == 0",
        ),
    ] {
        assert_eq!(
            written(helper, line)?.as_deref(),
            Some(expected),
            "{helper} {line}"
        );
    }
    Ok(())
}

#[test]
fn a_call_that_could_mean_something_else_stays() -> Result<(), String> {
    for (helper, line) in [
        // The helper does more than one call's work.
        ("def run(n):\n    return total(n) >= 0", "assert run(3)"),
        (
            "def run(n):\n    if n:\n        return 0\n    return total(n)",
            "assert run(3) == 0",
        ),
        (
            "def run(n):\n    n = 1\n    return total(n)",
            "assert run(3) == 0",
        ),
        (
            "def run(n):\n    log(n)\n    return total(n)",
            "assert run(3) == 0",
        ),
        (
            "def run(n):\n    got = total(n)\n    return Box(1, got)",
            "assert run(3) == 0",
        ),
        ("def run(*n):\n    return total(*n)", "assert run(3) == 0"),
        (
            "@fixture\ndef run(n):\n    return total(n)",
            "assert run(3) == 0",
        ),
        // The name may be another object when the test runs.
        (
            "def run(n):\n    return total(n)\n\n\nrun = fake",
            "assert run(3) == 0",
        ),
        (RUN, "mock.patch(\"test_core.run\"); assert run(3) == 0"),
        (RUN, "total = fake; assert run(3) == 0"),
        (RUN, "from other import total; assert run(3) == 0"),
        (RUN, "assert [run(3) for total in client] == [0]"),
        // The call may run later, or never.
        (RUN, "check = lambda: run(3)"),
        (RUN, "rows = (run(size) for size in [3])"),
        (RUN, "def later(): return run(3)"),
        // Another call passes an input the test does not show.
        (
            "def run(n):\n    return total(n)\n\n\nROWS = run(4)",
            "assert run(3) == 0",
        ),
        ("run = lambda n: total(n)", "assert run(3) == 0"),
        ("def run(*, n):\n    return total(n)", "assert run(3) == 0"),
        // The argument would run at another time, twice or not at all.
        (
            "def run(n):\n    return total(n, n)",
            "assert run(client.get()) == 0",
        ),
        (
            "def run(n):\n    return total(1)",
            "assert run(client.get()) == 0",
        ),
        (
            "def run(n):\n    return Box(1).left(n)",
            "assert run(client.get()) == 0",
        ),
        (RUN, "assert run(*size) == 0"),
        (RUN, "assert run(3, 4) == 0"),
        (RUN, "assert run() == 0"),
    ] {
        assert_eq!(written(helper, line)?, None, "{helper} {line}");
    }
    Ok(())
}
