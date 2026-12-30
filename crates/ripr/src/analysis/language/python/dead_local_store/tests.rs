use super::*;
use crate::analysis::language::python::owners_tests::extract_owners;
use std::path::Path;

fn rebound(source: &str, line: usize, old: &str) -> Result<bool, String> {
    let owners = extract_owners(Path::new("app/svc.py"), source);
    let owner = owners
        .iter()
        .find(|owner| owner.start_line <= line && line <= owner.end_line)
        .ok_or("fixture must parse an owner around the changed line")?;
    let line_text = source
        .lines()
        .nth(line - 1)
        .ok_or("fixture must hold the changed line")?;
    Ok(changed_local_rebound_unread(
        source,
        owner,
        line,
        line_text,
        Some(old),
    ))
}

const REBOUND: &str =
    "def respond(flag):\n    code = 21\n    code = 7\n    return {\"stable\": code}\n";

#[test]
fn a_store_rebound_before_any_read_is_unread() -> Result<(), String> {
    assert!(rebound(REBOUND, 2, "    code = 20")?);
    // A docstring, a comment and unrelated lines between do not matter.
    let source = "def respond(flag):\n    \"\"\"Respond.\"\"\"\n    code = 21  # tuned\n    other = flag\n    # code is reset below\n    code = 7\n    return {\"stable\": code, \"o\": other}\n";
    assert!(rebound(source, 3, "    code = 20  # tuned")?);
    // A plain name, literals with operators and a `#` inside a string value
    // still count as inert.
    let source = "def respond(flag):\n    code = flag\n    code = \"#7\"\n    return code\n";
    assert!(rebound(source, 2, "    code = None")?);
    let source = "def respond(flag):\n    code = 2 * 10 + 1\n    code = 7\n    return code\n";
    assert!(rebound(source, 2, "    code = 4 * 5")?);
    // A multi-line parameter list still names `flag` as a parameter.
    let source = "def respond(\n    flag: int = 0,\n    *rest,\n):\n    code = flag\n    code = 7\n    return code\n";
    assert!(rebound(source, 5, "    code = rest")?);
    Ok(())
}

#[test]
fn any_read_or_unsure_shape_keeps_the_credit() -> Result<(), String> {
    for (case, source, line, old) in [
        (
            "read before the rebinding",
            "def respond(flag):\n    code = 21\n    first = code\n    code = 7\n    return {\"a\": first, \"b\": code}\n",
            2,
            "    code = 20",
        ),
        (
            "rebinding reads the name",
            "def respond(flag):\n    code = 21\n    code = code + 1\n    return code\n",
            2,
            "    code = 20",
        ),
        (
            "augmented rebinding",
            "def respond(flag):\n    code = 21\n    code += 1\n    return code\n",
            2,
            "    code = 20",
        ),
        (
            "rebinding only on one branch",
            "def respond(flag):\n    code = 21\n    if flag:\n        code = 7\n    return code\n",
            2,
            "    code = 20",
        ),
        (
            "changed store inside a branch",
            "def respond(flag):\n    if flag:\n        code = 21\n    code = 7\n    return code\n",
            3,
            "        code = 20",
        ),
        (
            "changed store inside a loop",
            "def respond(items):\n    for item in items:\n        code = 21\n    code = 7\n    return code\n",
            3,
            "        code = 20",
        ),
        (
            "no rebinding",
            "def respond(flag):\n    code = 21\n    return code\n",
            2,
            "    code = 20",
        ),
        (
            "value calls code",
            "def respond(flag):\n    code = int(\"21\")\n    code = 7\n    return code\n",
            2,
            "    code = int(\"20\")",
        ),
        (
            "value divides",
            "def respond(flag):\n    code = 21 / flag\n    code = 7\n    return code\n",
            2,
            "    code = 20 / flag",
        ),
        (
            "f-string value",
            "def respond(flag):\n    code = f\"{flag}1\"\n    code = 7\n    return code\n",
            2,
            "    code = f\"{flag}0\"",
        ),
        (
            "global name",
            "def respond(flag):\n    global code\n    code = 21\n    code = 7\n    return code\n",
            3,
            "    code = 20",
        ),
        (
            "closure may read it",
            "def respond(flag):\n    read = lambda: code\n    code = 21\n    seen = read()\n    code = 7\n    return seen\n",
            3,
            "    code = 20",
        ),
        (
            "nested def",
            "def respond(flag):\n    def read():\n        return code\n    code = 21\n    seen = read()\n    code = 7\n    return seen\n",
            4,
            "    code = 20",
        ),
        (
            "locals() read",
            "def respond(flag):\n    code = 21\n    seen = dict(locals())\n    code = 7\n    return seen\n",
            2,
            "    code = 20",
        ),
        (
            "rebinding continues onto the next line",
            "def respond(flag):\n    code = 21\n    code = (\n        code + 1\n    )\n    return code\n",
            2,
            "    code = 20",
        ),
        (
            "old line stores another name",
            "def respond(flag):\n    code = 21\n    code = 7\n    return code\n",
            2,
            "    other = 20",
        ),
        (
            "a # inside a string hides no read",
            "def respond(flag):\n    code = 21\n    msg = \"#\" + str(code)\n    code = 7\n    return msg\n",
            2,
            "    code = 20",
        ),
        (
            "rebinding reads the name after a # in a string",
            "def respond(flag):\n    code = 21\n    code = \"#\" + code\n    return code\n",
            2,
            "    code = 20",
        ),
        (
            "yield value",
            "def respond(flag):\n    code = yield\n    code = 7\n    return code\n",
            2,
            "    code = 20",
        ),
        (
            "await value",
            "async def respond(flag):\n    code = await flag\n    code = 7\n    return code\n",
            2,
            "    code = await other",
        ),
        (
            "operator beside a name",
            "def respond(flag):\n    code = flag + 1\n    code = 7\n    return code\n",
            2,
            "    code = flag + 2",
        ),
        (
            "locals () with a space",
            "def respond(flag):\n    code = 21\n    seen = dict(locals ())\n    code = 7\n    return seen\n",
            2,
            "    code = 20",
        ),
        (
            "chained assignment keeps the value in another name",
            "def respond(flag):\n    code = kept = 21\n    code = 7\n    return kept\n",
            2,
            "    code = kept = 20",
        ),
        (
            "semicolon statement",
            "def respond(flag):\n    code = 21; seen = code\n    code = 7\n    return seen\n",
            2,
            "    code = 20; seen = code",
        ),
        (
            "a keyword argument of a call spread over lines is no rebinding",
            "def respond(flag):\n    code = 21\n    consume(\n    code = 7,\n    )\n    return code + 1\n",
            2,
            "    code = 20",
        ),
        (
            "a changed keyword argument of a call spread over lines is no store",
            "def respond(flag):\n    result = compute(\n    code = 21\n    )\n    code = 7\n    return result\n",
            3,
            "    code = 20",
        ),
        (
            "an operator beside None can raise",
            "def respond(flag):\n    code = 21\n    code = 7\n    return code\n",
            2,
            "    code = None + 1",
        ),
        (
            "an operator beside a string can raise",
            "def respond(flag):\n    code = \"a\" + 1\n    code = 7\n    return code\n",
            2,
            "    code = 21",
        ),
        (
            "a name that is not a parameter can be unbound",
            "def respond(flag):\n    code = later\n    later = 1\n    code = 7\n    return code\n",
            2,
            "    code = 21",
        ),
        (
            "a deleted parameter can be unbound",
            "def respond(flag):\n    del flag\n    code = flag\n    code = 7\n    return code\n",
            3,
            "    code = 21",
        ),
    ] {
        assert!(!rebound(source, line, old)?, "{case}: {source}");
    }
    Ok(())
}

#[test]
fn repo_mode_without_an_old_line_keeps_the_credit() -> Result<(), String> {
    let owners = extract_owners(Path::new("app/svc.py"), REBOUND);
    let owner = owners.first().ok_or("fixture must parse `respond`")?;
    assert!(!changed_local_rebound_unread(
        REBOUND,
        owner,
        2,
        "    code = 21",
        None
    ));
    Ok(())
}

#[test]
fn parameters_reads_each_name_without_markers_annotations_or_defaults() {
    assert_eq!(
        parameters(&["def f(self, a: int = (1, 2), *, b, **kw) -> int:"]),
        vec!["self", "a", "b", "kw"]
    );
    assert_eq!(
        parameters(&["def respond(", "    flag: int = 0,", "    *rest,", "):"]),
        vec!["flag", "rest"]
    );
}
