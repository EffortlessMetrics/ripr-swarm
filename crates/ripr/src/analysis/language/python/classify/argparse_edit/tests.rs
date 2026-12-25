#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::*;
use crate::analysis::language::python::owners_tests::extract_owners;
use std::path::Path;

type Check = Result<(), String>;

const TOOL: &str = "import argparse\n\ndef main(argv=None):\n    parser = argparse.ArgumentParser()\n    parser.add_argument(\"sizes\", nargs=\"*\", type=int)\n    parser.add_argument(\"-m\", \"--maxkb\", type=int, default=5000)\n    args = parser.parse_args(argv)\n    if args.maxkb < 0:\n        parser.error(\"maxkb must not be negative\")\n    return int(any(size > args.maxkb for size in args.sizes))\n";

/// The reading of `source` when its line holding `new` held `old` before.
fn edit(source: &str, new: &str, old: &str) -> Result<Option<ArgparseEdit>, String> {
    let owners = extract_owners(Path::new("tool.py"), source);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "main")
        .ok_or("no owner")?;
    let (index, line) = source
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains(new))
        .ok_or_else(|| format!("no line holds {new}"))?;
    Ok(argparse_edit(
        owner,
        source,
        index + 1,
        &line.replace(new, old),
    ))
}

#[test]
fn a_changed_option_default_is_read() -> Check {
    let expected = Some(ArgparseEdit::Default {
        argv: "argv".to_string(),
        flags: vec!["-m".to_string(), "--maxkb".to_string()],
        old: "500".to_string(),
        new: "5000".to_string(),
    });
    assert_eq!(edit(TOOL, "default=5000", "default=500")?, expected);
    // The keyword on a line of its own.
    let spread = TOOL.replace(
        "type=int, default=5000)",
        "type=int,\n        default=5000,\n    )",
    );
    assert_eq!(edit(&spread, "default=5000", "default=500")?, expected);
    Ok(())
}

#[test]
fn a_default_that_a_given_option_does_not_replace_is_not_read() -> Check {
    for (from, to) in [
        ("type=int, default", "action=\"append\", default"),
        ("type=int, default", "action=\"count\", default"),
        ("type=int, default", "action=Keep, default"),
        ("type=int, default", "**extra, default"),
        ("\"-m\", \"--maxkb\"", "\"maxkb\""),
        (
            "argparse.ArgumentParser()",
            "argparse.ArgumentParser(parents=[base])",
        ),
        ("argparse.ArgumentParser()", "make_parser()"),
        ("parse_args(argv)", "parse_args(argv[1:])"),
        ("parse_args(argv)", "parse_args(argv or list(DEFAULTS))"),
        ("    args = ", "    register(parser)\n    args = "),
        (
            "    args = ",
            "    parser.set_defaults(maxkb=1)\n    args = ",
        ),
        ("    args = ", "    argv = argv or []\n    args = "),
        ("nargs=\"*\"", "nargs=\"...\""),
        (
            "import argparse\n",
            "import argparse\nimport fake as argparse\n",
        ),
        (
            "import argparse\n",
            "import argparse\nargparse.ArgumentParser = Fake\n",
        ),
        ("def main", "@cached\ndef main"),
    ] {
        let source = TOOL.replace(from, to);
        assert_ne!(source, TOOL, "{from}");
        assert_eq!(edit(&source, "default=5000", "default=500")?, None, "{to}");
    }
    // Something besides the default differs.
    assert_eq!(
        edit(TOOL, "type=int, default=5000", "type=str, default=500")?,
        None
    );
    Ok(())
}

#[test]
fn a_changed_error_text_is_read() -> Check {
    assert_eq!(
        edit(TOOL, "must not be negative", "is negative")?,
        Some(ArgparseEdit::ErrorText {
            call: "parser.error(...)".to_string(),
            new: "maxkb must not be negative".to_string(),
        })
    );
    let computed = TOOL.replace(
        "\"maxkb must not be negative\"",
        "f\"{args.maxkb} negative\"",
    );
    assert_eq!(edit(&computed, "negative\"", "below\"")?, None);
    let other = TOOL.replace("argparse.ArgumentParser()", "Quiet()");
    assert_eq!(edit(&other, "must not be negative", "is negative")?, None);
    Ok(())
}

#[test]
fn an_argument_list_passes_the_option_or_leaves_it_out() -> Check {
    let flags = ["-m".to_string(), "--maxkb".to_string()];
    let passes = |line: &str| {
        listed_arguments(line, "main")
            .map(|lists| lists.iter().all(|list| passes_option(list, &flags)))
    };
    for call in [
        "main(['--maxkb', '9', '10'])",
        "main(argv=['10', '--maxkb=9'])",
        "main((str(path), '-m', '9'))",
        "assert tool.main(['--maxkb', '9', str(path)]) == 1",
        "code = main(['--maxkb', '9'])",
    ] {
        assert_eq!(passes(call), Some(true), "{call}");
    }
    for call in [
        "main(['10'])",
        "assert main(['-m', '9']) == main(['10'])",
        "main([])",
        "main(['--', '--maxkb', '9'])",
        "main(['--max', '9'])",
        "main([flag, '9'])",
        "main(['--maxkb', '9', '--help'])",
    ] {
        assert_eq!(passes(call), Some(false), "{call}");
    }
    for call in [
        "main(argv)",
        "main(['--maxkb', *rest])",
        "main()",
        "main(['-m'], 1)",
        "assert run(['-m'])",
        "with x: main(['-m'])",
    ] {
        assert_eq!(passes(call), None, "{call}");
    }
    Ok(())
}

#[test]
fn only_a_closing_script_guard_is_set_aside() {
    let file = Path::new("tool.py");
    let guard = "if __name__ == \"__main__\":\n    raise SystemExit(main())\n";
    let source = format!("{TOOL}\n{guard}");
    assert_eq!(script_guard_start(file, &source), Some(TOOL.len() + 1));
    assert_eq!(
        script_guard_start(file, &format!("{source}\nRESULT = main([])\n")),
        None
    );
    assert_eq!(script_guard_start(file, TOOL), None);
}
