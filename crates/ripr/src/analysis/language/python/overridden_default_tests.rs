#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! A changed parameter default that every strong related test passes itself
//! (#20448).

use super::owners_tests::{extract_owners, extract_tests};
use super::*;

const CLIP: &str = "def clip(text, width=80):\n    return text[:width]\n";

fn reading(source: &str, test: &str) -> Result<(ExposureClass, String), String> {
    let file = Path::new("lib.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(Path::new("tests/test_lib.py"), test);
    let finding = classify_change_with_source(
        file,
        1,
        "def clip(text, width=80):",
        Some("def clip(text, width=78):"),
        &owners,
        &tests,
        Some(source),
    )
    .ok_or_else(|| "the default change should classify".to_string())?;
    Ok((finding.class, finding.missing.join("\n")))
}

#[test]
fn a_default_every_module_call_passes_is_not_exposed() -> Result<(), String> {
    for test in [
        // The issue's pair: positional and keyword.
        "import lib\n\n\ndef test_clip():\n    assert lib.clip(\"abcdef\", 3) == \"abc\"\n\n\ndef test_clip_kw():\n    assert lib.clip(\"abcdef\", width=2) == \"ab\"\n",
        "import lib as l\n\n\ndef test_clip():\n    assert l.clip(\"abcdef\", 3) == \"abc\"\n",
        "from lib import clip as c\n\n\ndef test_clip():\n    assert c(\"abcdef\", 3) == \"abc\"\n",
        // An import inside the test is not a use of the function.
        "def test_clip():\n    from lib import clip\n\n    assert clip(\"abcdef\", 3) == \"abc\"\n",
    ] {
        let (class, missing) = reading(CLIP, test)?;
        assert_eq!(class, ExposureClass::WeaklyExposed, "{test}");
        assert!(missing.contains("without `width`"), "{test}: {missing}");
    }
    Ok(())
}

#[test]
fn a_test_that_can_use_the_default_keeps_the_credit() -> Result<(), String> {
    for test in [
        "import lib\n\n\ndef test_clip():\n    assert lib.clip(\"a\" * 90) == \"a\" * 78\n",
        // One call passes the width and another does not, either way round.
        "import lib\nfrom lib import clip\n\n\ndef test_clip():\n    assert clip(\"abcdef\", 3) == \"abc\"\n    assert lib.clip(\"a\" * 90) == \"a\" * 78\n",
        "from lib import clip\n\n\ndef test_clip():\n    assert clip(clip(\"a\" * 90), 79) == \"a\" * 78\n",
        // The function passed as a value may be called without the width.
        "import lib\n\n\ndef test_clip():\n    f = lib.clip\n    assert lib.clip(\"abcdef\", 3) == \"abc\"\n    assert f(\"a\" * 90) == \"a\" * 78\n",
        "import lib\n\n\ndef test_clip():\n    args = (\"a\" * 90,)\n    assert lib.clip(*args) == \"a\" * 78\n",
    ] {
        let (class, _) = reading(CLIP, test)?;
        assert_eq!(class, ExposureClass::Exposed, "{test}");
    }
    Ok(())
}

#[test]
fn a_function_that_leaves_the_default_to_the_owner_keeps_the_credit() -> Result<(), String> {
    let source = format!(
        "{CLIP}\n\ndef title(text):\n    return clip(text)\n\n\ndef page(text):\n    return title(text)\n\n\ndef short(text):\n    return clip(text, 3)\n"
    );
    let test = |other: &str, expected: &str| {
        format!(
            "import lib\n\n\ndef test_clip():\n    assert lib.clip(\"abcdef\", 3) == \"abc\"\n    assert lib.{other}(\"a\" * 90) == {expected}\n"
        )
    };
    for other in ["title", "page"] {
        let (class, _) = reading(&source, &test(other, "\"a\" * 78"))?;
        assert_eq!(class, ExposureClass::Exposed, "{other}");
    }
    let (class, _) = reading(&source, &test("short", "\"aaa\""))?;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    Ok(())
}

/// #20798 review: a use of the owner in its own file that is not a call
/// passing the width can reach the default through whatever holds it.
#[test]
fn a_use_of_the_owner_that_is_no_full_call_keeps_the_credit() -> Result<(), String> {
    for (rest, use_of_it) in [
        ("def wrap(t): return clip(t)\n", "lib.wrap(X)"),
        ("def wrap(t):\n    return f\"{clip(t)}\"\n", "lib.wrap(X)"),
        (
            "def wrap(ts):\n    return list(map(clip, ts))\n",
            "lib.wrap([X])[0]",
        ),
        ("def wrap(t, f=clip):\n    return f(t)\n", "lib.wrap(X)"),
        ("def pick(): return clip\n", "lib.pick()(X)"),
        ("short = clip\n", "lib.short(X)"),
        (
            "FNS = {\"c\": clip}\n\n\ndef run(k, t):\n    return FNS[k](t)\n",
            "lib.run(\"c\", X)",
        ),
        (
            "def run(t):\n    return globals()[\"clip\"](t)\n",
            "lib.run(X)",
        ),
        (
            "def deco(f):\n    def inner(*a):\n        return clip(f(*a))\n\n    return inner\n\n\n@deco\ndef name(t):\n    return t\n",
            "lib.name(X)",
        ),
        ("TABLE = {\n    \"a\": clip(X),\n}\n", "lib.TABLE[\"a\"]"),
        ("HEAD, SIZE = clip(X), 1\n", "lib.HEAD"),
        ("ROWS = []\nROWS.append(clip(X))\n", "lib.ROWS[0]"),
        ("if len(X):\n    HEAD = clip(X)\n", "lib.HEAD"),
        (
            "HEAD = None\n\n\ndef init():\n    global HEAD\n    HEAD = clip(X)\n\n\ninit()\n",
            "lib.HEAD",
        ),
        (
            "class Title:\n    def __init__(self, t):\n        self.t = clip(t)\n\n\ndef build(t):\n    return Title(t)\n",
            "lib.build(X).t",
        ),
    ] {
        let source = format!("{CLIP}\n\nX = \"a\" * 90\n\n\n{rest}");
        let test = format!(
            "import lib\n\nX = \"a\" * 90\n\n\ndef test_clip():\n    assert lib.clip(\"abcdef\", 3) == \"abc\"\n    assert {use_of_it} == \"a\" * 78\n"
        );
        let (class, _) = reading(&source, &test)?;
        assert_eq!(class, ExposureClass::Exposed, "{rest}");
        // The same file earns the test nothing while it leaves that use out.
        let unused =
            "import lib\n\n\ndef test_clip():\n    assert lib.clip(\"abcdef\", 3) == \"abc\"\n";
        let (class, _) = reading(&source, unused)?;
        assert_eq!(class, ExposureClass::WeaklyExposed, "{rest}");
    }
    Ok(())
}

/// The same through another file, of which only its functions are known.
#[test]
fn a_use_of_the_owner_in_another_file_keeps_the_credit() -> Result<(), String> {
    let read = |other: &str, test: &str| -> Result<ExposureClass, String> {
        let file = Path::new("lib.py");
        let mut owners = extract_owners(file, CLIP);
        owners.extend(extract_owners(Path::new("other.py"), other));
        let test = format!(
            "import lib\nimport other\n\nX = \"a\" * 90\n\n\ndef test_clip():\n    assert lib.clip(\"abcdef\", 3) == \"abc\"\n    assert {test}\n"
        );
        classify_change_with_source(
            file,
            1,
            "def clip(text, width=80):",
            Some("def clip(text, width=78):"),
            &owners,
            &extract_tests(Path::new("tests/test_lib.py"), &test),
            Some(CLIP),
        )
        .map(|finding| finding.class)
        .ok_or_else(|| "the default change should classify".to_string())
    };
    for (other, test) in [
        (
            "from lib import clip as c\n\n\ndef inner(t):\n    return c(t)\n\n\ndef outer(t):\n    return inner(t)\n",
            "other.outer(X) == \"a\" * 78",
        ),
        (
            "import lib\n\n\nclass Title:\n    def __init__(self, t):\n        self.t = lib.clip(t)\n",
            "other.Title(X).t == \"a\" * 78",
        ),
        (
            "import lib\n\n\ndef each(ts):\n    return list(map(lib.clip, ts))\n",
            "other.each([X]) == [\"a\" * 78]",
        ),
        (
            "from lib import clip\n\nHEAD = clip(\"a\" * 90)\n",
            "other.HEAD == \"a\" * 78",
        ),
    ] {
        assert_eq!(read(other, test)?, ExposureClass::Exposed, "{other}");
    }
    let apart = "from lib import clip\n\n\ndef title(t):\n    return clip(t)\n\n\ndef same(t):\n    return t\n";
    assert_eq!(
        read(apart, "other.same(1) == 1")?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}
