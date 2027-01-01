//! Unit tests for the environment-read recognizer (#17987).

use super::reads_environment;

#[test]
fn environment_reads_are_recognized_by_identifier_root() {
    for condition in [
        "process.env.RUN_SLOW",
        "!process.env.NEVER_SET_X",
        "process.platform === 'win32'",
        "process.version",
        "process.versions.node < '20'",
        "process.arch !== \"x64\"",
        "os.platform() === 'darwin'",
        "globalThis.process?.env?.CI",
        "flag && process . env . CI",
        // A keyword operator before the root still ends at a token boundary.
        "'CI' in process.env",
        "typeof process.env.CI === 'string'",
        "void process.env.CI",
        "process ?. env ?. CI",
        "await process.env.CI",
        "a ? process.env.X : y",
        "flag &&\n\tprocess\n  .env.CI",
        "os.platform () === 'win32'",
        "os\n  .platform\n  ()",
    ] {
        assert!(reads_environment(condition), "{condition}");
    }
    for condition in [
        "result.ok",
        "subprocess.env.X",
        "macos.platform()",
        "processed.environment",
        "process.exitCode",
        "n > 0",
        "inprocess.env",
        "typeofprocess.env",
    ] {
        assert!(!reads_environment(condition), "{condition}");
    }
}

/// Whether an `if` without an `else` leaves is no at once. Each level used to
/// ask by walking the rest of the nest.
#[test]
fn nested_ifs_without_an_else_are_not_walked_again_per_level() {
    let depth = 200;
    let read = |innermost: &str| {
        let source = format!(
            "{}{innermost}{}",
            "if (a > 1) { ".repeat(depth),
            " }".repeat(depth)
        );
        let allocator = oxc_allocator::Allocator::default();
        let parsed =
            oxc_parser::Parser::new(&allocator, &source, oxc_span::SourceType::ts()).parse();
        assert_eq!(parsed.program.body.len(), 1, "the source parses");
        super::super::oracle::COMPLETION_READS.with(|reads| reads.set(0));
        let exits = parsed
            .program
            .body
            .iter()
            .any(|stmt| super::environment_exit(stmt, &source).is_some());
        let reads = super::super::oracle::COMPLETION_READS.with(std::cell::Cell::get);
        (exits, reads)
    };
    // Per level: the block, the one statement in it, and that statement again
    // on its own.
    assert_eq!(read("return;"), (false, 3 * depth));
    assert_eq!(read("if (process.env.CI) return;"), (true, 0));
}

/// The chain has a sibling, so the exit check is needed even though the
/// chain ultimately holds no return. One search covers every inner arm.
#[test]
fn braceless_chain_without_a_return_is_searched_once() -> Result<(), String> {
    use super::RETURN_READS;
    for depth in [500, 2_000] {
        let source = format!("if(true)\n{}y();\nz();\n", "if(x)\n".repeat(depth - 1));
        let (exit, reads) = super::super::parse_on_worker(
            std::path::Path::new("tests/m.test.ts"),
            &source,
            |_, text, allocator| {
                let parsed =
                    oxc_parser::Parser::new(allocator, text, oxc_span::SourceType::ts()).parse();
                let [chain, _] = parsed.program.body.as_slice() else {
                    return None;
                };
                if !parsed.errors.is_empty() {
                    return None;
                }
                RETURN_READS.set(0);
                let exit = super::environment_exit(chain, text).is_some();
                Some((exit, RETURN_READS.get()))
            },
        )?
        .ok_or_else(|| format!("could not parse the {depth}-deep chain and its sibling"))?;
        assert!(!exit);
        assert!(
            (1..=depth).contains(&reads),
            "{depth}-deep return search read {reads} statements"
        );
    }
    Ok(())
}

/// Whether the first statement of `body` can end the test on a condition from
/// outside it.
fn exits(body: &str) -> bool {
    let imports =
        "import { load, READY, store } from '../src/m';\nconst { probe } = require('./probe');\n";
    let source = format!("{imports}function ready() {{ return true; }}\n{body}");
    let allocator = oxc_allocator::Allocator::default();
    let parsed = oxc_parser::Parser::new(&allocator, &source, oxc_span::SourceType::ts()).parse();
    let last = parsed.program.body.last();
    last.is_some_and(|stmt| super::environment_exit(stmt, &source).is_some())
}

#[test]
fn a_return_decided_outside_the_test_ends_it() {
    for guard in [
        "if (load(0) > 0) return;",
        "if (load(0) > 0) { return; }",
        "if (Date.now() > 0) return;",
        "if (result.ok) if (process.env.CI) return;",
        "if (x) if (process.env.CI) return;",
        "if (READY && x) if (READY) return;",
        "if ([1].length) return;",
        "if (!READY) return;",
        "if (probe(1)) return;",
        "if (typeof window === 'undefined') return;",
        "{ if (load(0)) return; }",
        "switch (load(0) > 0) { case true: return; }",
        "switch (process.platform) { case 'win32': return; }",
    ] {
        assert!(exits(guard), "{guard}");
    }
    for guard in [
        // The test's own data, or what it did to a module's object.
        "if (!result.ok) return;",
        "if (load(input) > 0) return;",
        "if (store.ready) return;",
        "if (READY && x) if (READY.member) return;",
        // A return in a dead arm is not a return in the chosen arm.
        "if (x) if (false) return; else if (process.env.CI) work();",
        "if (x) if (true) if (process.env.CI) work(); else other(); else return;",
        "if (!ready()) return;",
        "if (load(() => done)) return;",
        // A taken guard fails the test, or ends something else.
        "if (load(0) < 0) throw new Error();",
        "if (load(0) > 0) { rows.forEach(() => { return; }); }",
        "if (false) return;",
        "switch (load(0)) { case 1: break; }",
    ] {
        assert!(!exits(guard), "{guard}");
    }
}
