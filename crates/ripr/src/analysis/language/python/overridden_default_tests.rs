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
