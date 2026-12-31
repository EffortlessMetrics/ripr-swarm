//! Scan-count oracle for the per-thread module parse memo (#17677).
//!
//! Each test drives the production wrapper
//! (`source_facts::parse_module_result`) and counts real parser runs, so a
//! wrapper that bypasses the memo goes red here even though its answers match.

use super::super::source_facts::parse_module_result;
use super::*;
use std::path::Path;

type Check = Result<(), String>;

const OWNER: &str = "def is_adult(age):\n    return age > 18\n\n\ndef clamp(v, lo, hi):\n    if v > hi:\n        return hi\n    return v\n";

fn parses_during(run: impl FnOnce() -> Check) -> Result<usize, String> {
    let before = uncached_module_parses();
    run()?;
    Ok(uncached_module_parses() - before)
}

#[test]
fn repeated_asks_of_one_module_text_parse_it_once() -> Check {
    let first = parse_module_result(Path::new("shop/pricing.py"), OWNER)?;
    let parses = parses_during(|| {
        for _ in 0..20 {
            let again = parse_module_result(Path::new("shop/pricing.py"), OWNER)?;
            if again != first {
                return Err("a memo hit returned a different tree".to_string());
            }
        }
        Ok(())
    })?;
    if parses != 0 {
        return Err(format!("20 repeated asks ran {parses} parses, expected 0"));
    }
    Ok(())
}

#[test]
fn the_path_does_not_split_the_memo() -> Check {
    let text = format!("{OWNER}\n# path-independent\n");
    let parses = parses_during(|| {
        parse_module_result(Path::new("a.py"), &text)?;
        parse_module_result(Path::new("<owner>"), &text)?;
        parse_module_result(Path::new("pkg/b.py"), &text)?;
        Ok(())
    })?;
    if parses != 1 {
        return Err(format!(
            "three paths for one text ran {parses} parses, expected 1"
        ));
    }
    Ok(())
}

#[test]
fn distinct_texts_each_parse_once() -> Check {
    let texts: Vec<String> = (0..5).map(|n| format!("VALUE_{n} = {n}\n")).collect();
    let parses = parses_during(|| {
        for _ in 0..3 {
            for text in &texts {
                parse_module_result(Path::new("m.py"), text)?;
            }
        }
        Ok(())
    })?;
    if parses != texts.len() {
        return Err(format!(
            "5 texts asked 3 times ran {parses} parses, expected 5"
        ));
    }
    Ok(())
}

#[test]
fn a_syntax_error_is_memoized_with_the_same_refusal() -> Check {
    let broken = "def broken(:\n    return 1\n";
    let mut refusals = Vec::new();
    let parses = parses_during(|| {
        for path in ["x.py", "y.py"] {
            match parse_module_result(Path::new(path), broken) {
                Ok(_) => return Err("a syntax error parsed".to_string()),
                Err(reason) => refusals.push(reason),
            }
        }
        Ok(())
    })?;
    if parses != 1 {
        return Err(format!(
            "a repeated syntax error ran {parses} parses, expected 1"
        ));
    }
    if refusals.first() != refusals.last() || !refusals[0].starts_with("parse_error: ") {
        return Err(format!(
            "refusals differ or lost their prefix: {refusals:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_nesting_budget_refusal_never_reaches_the_parser() -> Check {
    let deep = format!("x = {}1{}\n", "(".repeat(200), ")".repeat(200));
    let parses = parses_during(|| {
        for _ in 0..2 {
            match parse_module_result(Path::new("deep.py"), &deep) {
                Ok(_) => return Err("an over-budget text parsed".to_string()),
                Err(reason) if reason.starts_with("parse_budget: ") => {}
                Err(reason) => return Err(format!("unexpected refusal: {reason}")),
            }
        }
        Ok(())
    })?;
    if parses != 0 {
        return Err(format!(
            "an over-budget text ran {parses} parses, expected 0"
        ));
    }
    Ok(())
}

#[test]
fn a_full_memo_is_cleared_and_reparses() -> Check {
    let first = "FIRST = 1\n";
    parse_module_result(Path::new("m.py"), first)?;
    // Fill the memo past its entry budget with other texts.
    for n in 0..MEMO_ENTRIES {
        parse_module_result(Path::new("m.py"), &format!("FILL_{n} = {n}\n"))?;
    }
    let parses = parses_during(|| parse_module_result(Path::new("m.py"), first).map(|_| ()))?;
    if parses != 1 {
        return Err(format!(
            "an evicted text ran {parses} parses on its next ask, expected 1"
        ));
    }
    Ok(())
}

/// A comment-only module of exactly `bytes` bytes: cheap to parse at any size.
fn comment_module(bytes: usize) -> String {
    let mut text = "#".repeat(bytes.saturating_sub(1));
    text.push('\n');
    text
}

#[test]
fn a_memo_over_its_byte_budget_is_cleared_and_reparses() -> Check {
    let first = "FIRST_BYTES = 1\n";
    parse_module_result(Path::new("m.py"), first)?;
    // Two texts that fit the per-text cap but together pass the byte budget.
    let big_a = comment_module(MEMO_TEXT_BYTES);
    let big_b = format!("{}#\n", comment_module(MEMO_TEXT_BYTES - 2));
    if big_a.len() + big_b.len() + first.len() <= MEMO_SOURCE_BYTES {
        return Err("the fill texts do not pass the byte budget".to_string());
    }
    parse_module_result(Path::new("a.py"), &big_a)?;
    parse_module_result(Path::new("b.py"), &big_b)?;
    let parses = parses_during(|| parse_module_result(Path::new("m.py"), first).map(|_| ()))?;
    if parses != 1 {
        return Err(format!(
            "a text cleared by the byte budget ran {parses} parses, expected 1"
        ));
    }
    Ok(())
}

#[test]
fn a_text_over_the_per_text_cap_bypasses_the_memo() -> Check {
    let huge = comment_module(MEMO_TEXT_BYTES + 1);
    let parses = parses_during(|| {
        parse_module_result(Path::new("huge.py"), &huge)?;
        parse_module_result(Path::new("huge.py"), &huge)?;
        Ok(())
    })?;
    if parses != 2 {
        return Err(format!(
            "an over-cap text asked twice ran {parses} parses, expected 2"
        ));
    }
    Ok(())
}

/// Functions no case below asks about, so a copy of the whole file outweighs
/// every copy of an assertion or a function body.
fn filler() -> String {
    (0..60)
        .map(|n| format!("def filler_{n}(value):\n    return value * {n} + {n}\n\n\n"))
        .collect()
}

/// One changed line of `body`, classified against `tests`: how many times the
/// whole file was copied, in text bytes, and the length of the file.
fn copied_for(body: &str, new: &str, old: &str, tests: &str) -> Result<(usize, usize), String> {
    let source = format!("{}{body}", filler());
    let file = Path::new("subject.py");
    let line = source
        .lines()
        .position(|line| line == new)
        .ok_or_else(|| format!("no line {new:?}"))?
        + 1;
    let owners = super::super::owners_tests::extract_owners(file, &source);
    let tests = super::super::owners_tests::extract_tests(Path::new("test_subject.py"), tests);
    if tests.is_empty() {
        return Err("the case has no test".to_string());
    }
    let before = copied_tree_bytes();
    super::super::classify::classify_change_with_source(
        file,
        line,
        new,
        Some(old),
        &owners,
        &tests,
        Some(&source),
    )
    .ok_or_else(|| format!("no finding for {new:?}"))?;
    Ok((copied_tree_bytes() - before, source.len()))
}

#[test]
fn a_changed_line_does_not_copy_its_whole_file_per_reader() -> Check {
    let cases = [
        (
            "returned local",
            "def total(n):\n    result = n + 1\n    return result\n",
            "    result = n + 1",
            "    result = n + 2",
            "from subject import total\n\n\ndef test_total():\n    assert total(1) == 2\n",
        ),
        (
            "guard of a raise",
            "def check(n):\n    if n > 3:\n        raise ValueError(\"too big\")\n    return int(n)\n",
            "    if n > 3:",
            "    if n > 4:",
            "import pytest\nfrom subject import check\n\n\ndef test_check():\n    with pytest.raises(ValueError, match=\"invalid literal\"):\n        check(\"x\")\n",
        ),
        (
            "raised message",
            "def check(n):\n    if n > 3:\n        raise ValueError(\"too big\")\n    return int(n)\n",
            "        raise ValueError(\"too big\")",
            "        raise ValueError(\"too large\")",
            "import pytest\nfrom subject import check\n\n\ndef test_check():\n    with pytest.raises(ValueError):\n        check(5)\n",
        ),
        (
            "case of a match",
            "def name(kind):\n    match kind:\n        case \"a\" | \"b\":\n            return 1\n        case _:\n            return 2\n",
            "        case \"a\" | \"b\":",
            "        case \"a\":",
            "from subject import name\n\n\ndef test_name():\n    assert name(\"a\") == 1\n",
        ),
        (
            "constructor argument",
            "class Context:\n    def __init__(self, role):\n        self.role = role\n        self.size = 1\n\n\ndef make():\n    return Context(\"b\")\n",
            "    return Context(\"b\")",
            "    return Context(\"a\")",
            "from subject import make\n\n\ndef test_make():\n    assert make().size == 1\n",
        ),
    ];
    let mut wrong = Vec::new();
    for (name, body, new, old, tests) in cases {
        let (copied, whole) = copied_for(body, new, old, tests)?;
        // `later_raise` still copies the tree once per line (#22534 ends that).
        if copied >= 2 * whole {
            wrong.push(format!(
                "{name}: copied {copied} bytes of a {whole} byte file"
            ));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}
