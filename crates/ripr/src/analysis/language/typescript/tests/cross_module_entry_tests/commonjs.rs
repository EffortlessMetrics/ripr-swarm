//! The cross-module caller chain over CommonJS bindings (#20609,
//! micromatch/picomatch): every test enters through `require('..')`, whose
//! wrapper calls `lib/picomatch.js`, which calls `lib/parse.js`. The chain
//! stopped at the first `require`, so an owner the suite runs read
//! `no_static_path` while its ES twin read `static_unknown`.

use super::*;

const INDEX: &str = "'use strict';\nconst pico = require('./lib/picomatch');\nfunction picomatch(glob, options) {\n  return pico(glob, options);\n}\nmodule.exports = picomatch;\n";
const LIB: &str = "'use strict';\nconst parse = require('./parse');\nconst picomatch = (glob, options) => {\n  if (glob === '') {\n    return 0;\n  }\n  return parse(glob, options);\n};\nmodule.exports = picomatch;\n";
const PARSE: &str = "'use strict';\nconst parse = (input, options) => {\n  if (input.length > 3) {\n    return 2;\n  }\n  return 1;\n};\nmodule.exports = parse;\n";
const PARSE_LINE: &str = "  if (input.length > 3) {";
const TEST: &str = "const assert = require('assert');\nconst picomatch = require('..');\ndescribe('picomatch', () => {\n  it('counts', () => {\n    assert.strictEqual(picomatch('ab'), 1);\n    assert.strictEqual(picomatch('abcd'), 2);\n    assert.strictEqual(picomatch(''), 0);\n  });\n});\n";

fn package() -> Files<'static> {
    vec![
        (
            "package.json",
            "{\"name\":\"p\",\"version\":\"1.0.0\",\"main\":\"index.js\"}\n".to_string(),
        ),
        ("index.js", INDEX.to_string()),
        ("lib/picomatch.js", LIB.to_string()),
        ("lib/parse.js", PARSE.to_string()),
        ("test/api.js", TEST.to_string()),
    ]
}

/// `source` with the one occurrence of `from` replaced.
fn edit(source: &str, from: &str, to: &str) -> Result<String, String> {
    match source.matches(from).count() {
        1 => Ok(source.replace(from, to)),
        count => Err(format!("`{from}` occurs {count} times")),
    }
}

fn parse_finding(label: &str, files: &Files<'_>, owner: &str) -> Result<Finding, String> {
    finding_at(label, files, "lib/parse.js", PARSE_LINE, owner)
}

fn assert_unknown_through_caller(label: &str, finding: &Finding) {
    assert!(
        relates_through_entry(finding),
        "{label}: {:?}",
        finding.related_tests
    );
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{label}");
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("only through cross-module callers")),
        "{label}: missing: {:?}",
        finding.missing
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.contains("repair_packet_ready: true")),
        "{label}: {:?}",
        finding.evidence
    );
}

#[test]
fn a_required_function_relates_through_its_commonjs_callers() -> Result<(), String> {
    let files = package();
    assert_unknown_through_caller(
        "cjs-two-hops",
        &parse_finding("cjs-two-hops", &files, "parse")?,
    );
    assert_unknown_through_caller(
        "cjs-one-hop",
        &finding_at(
            "cjs-one-hop",
            &files,
            "lib/picomatch.js",
            "    return 0;",
            "picomatch",
        )?,
    );
    Ok(())
}

#[test]
fn every_export_form_of_the_owner_relates() -> Result<(), String> {
    let named_parse = edit(
        PARSE,
        "module.exports = parse;",
        "module.exports = { parse };",
    )?;
    let named_lib = edit(LIB, "const parse =", "const { parse } =")?;
    for (label, owner, parse, lib) in [
        (
            "cjs-object",
            "parse",
            named_parse.clone(),
            named_lib.clone(),
        ),
        (
            "cjs-exports-dot",
            "parse",
            edit(PARSE, "module.exports = parse;", "exports.parse = parse;")?,
            edit(LIB, "require('./parse')", "require('./parse').parse")?,
        ),
        (
            "cjs-inline-named",
            "parse",
            edit(
                &edit(PARSE, "const parse =", "exports.parse =")?,
                "module.exports = parse;\n",
                "",
            )?,
            named_lib.clone(),
        ),
        (
            "cjs-inline-whole",
            "default",
            edit(
                &edit(PARSE, "const parse =", "module.exports =")?,
                "module.exports = parse;\n",
                "",
            )?,
            LIB.to_string(),
        ),
        (
            "cjs-renamed-pick",
            "parse",
            named_parse,
            edit(
                &edit(LIB, "const parse =", "const { parse: run } =")?,
                "return parse(",
                "return run(",
            )?,
        ),
        (
            "cjs-private-helper",
            "inner",
            edit(
                &edit(PARSE, "const parse =", "const inner =")?,
                "module.exports = parse;",
                "const parse = (text) => inner(text);\nmodule.exports = parse;",
            )?,
            LIB.to_string(),
        ),
    ] {
        let files = with(
            with(package(), "lib/parse.js", parse),
            "lib/picomatch.js",
            lib,
        );
        assert_unknown_through_caller(label, &parse_finding(label, &files, owner)?);
    }
    Ok(())
}

#[test]
fn a_commonjs_barrel_on_the_chain_relates() -> Result<(), String> {
    for (label, barrel, lib) in [
        (
            "cjs-forward",
            "module.exports = require('./parse');\n",
            edit(LIB, "'./parse'", "'./barrel'")?,
        ),
        (
            "cjs-named-forward",
            "module.exports = { parse: require('./parse') };\n",
            edit(
                LIB,
                "const parse = require('./parse')",
                "const { parse } = require('./barrel')",
            )?,
        ),
    ] {
        let files = with(
            with(package(), "lib/picomatch.js", lib),
            "lib/barrel.js",
            barrel.to_string(),
        );
        assert_unknown_through_caller(label, &parse_finding(label, &files, "parse")?);
    }
    Ok(())
}

/// A test that calls the changed function itself keeps its own verdict.
#[test]
fn a_direct_require_of_the_owner_keeps_its_verdict() -> Result<(), String> {
    let direct = edit(
        &edit(TEST, "require('..')", "require('../lib/parse')")?,
        "    assert.strictEqual(picomatch(''), 0);\n",
        "",
    )?;
    let files = with(package(), "test/parse.js", direct);
    let finding = parse_finding("cjs-direct", &files, "parse")?;
    assert_ne!(finding.class, ExposureClass::StaticUnknown);
    assert_ne!(finding.class, ExposureClass::NoStaticPath);
    Ok(())
}

/// Each variant changes one element of the related package, and the binding
/// then no longer holds, or cannot be shown to hold, the changed function.
#[test]
fn a_binding_that_may_not_hold_the_owner_adds_no_hop() -> Result<(), String> {
    let second_write = "if (process.env.X) { module.exports = (x) => 1; }\n";
    let named_parse = edit(
        PARSE,
        "module.exports = parse;",
        "module.exports = { parse };",
    )?;
    let named_lib = edit(LIB, "const parse =", "const { parse } =")?;
    for (label, path, source) in [
        (
            "cjs-reassigned",
            "lib/picomatch.js",
            edit(
                LIB,
                "const parse = require('./parse');",
                "let parse = require('./parse');\nparse = (x) => 1;",
            )?,
        ),
        (
            "cjs-shadowed",
            "lib/picomatch.js",
            edit(LIB, "(glob, options) =>", "(glob, options, parse) =>")?,
        ),
        (
            "cjs-passed-as-value",
            "lib/picomatch.js",
            edit(
                LIB,
                "return parse(glob, options)",
                "return [glob].map(parse)",
            )?,
        ),
        (
            "cjs-own-require",
            "lib/picomatch.js",
            format!("const require = (name) => () => 1;\n{LIB}"),
        ),
        ("cjs-named-of-whole", "lib/picomatch.js", named_lib.clone()),
        (
            "cjs-unproved-caller",
            "lib/picomatch.js",
            format!("{LIB}{second_write}"),
        ),
        ("cjs-whole-of-named", "lib/parse.js", named_parse),
        (
            "cjs-gate-refused",
            "lib/parse.js",
            format!("{PARSE}{second_write}"),
        ),
        (
            "cjs-esm-default",
            "lib/parse.js",
            edit(PARSE, "module.exports = parse;", "export default parse;")?,
        ),
        (
            "cjs-mocked",
            "test/api.js",
            format!("jest.mock('../lib/parse');\n{TEST}"),
        ),
    ] {
        let files = with(package(), path, source);
        assert_parsed(label, &files, &[("lib/parse.js", "parse")]);
        let finding = parse_finding(label, &files, "parse")?;
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
    }
    // The name is exported, bound to another function.
    let rebound = edit(
        PARSE,
        "module.exports = parse;",
        "const other = (x) => 1;\nmodule.exports = { parse: other };",
    )?;
    let files = with(
        with(package(), "lib/parse.js", rebound),
        "lib/picomatch.js",
        named_lib,
    );
    let finding = parse_finding("cjs-rebound-slot", &files, "parse")?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    // `require()` of a module that writes `exports.default` is its export
    // object, not the forwarded function.
    let files = with(
        with(
            package(),
            "lib/picomatch.js",
            edit(LIB, "'./parse'", "'./barrel'")?,
        ),
        "lib/barrel.js",
        "exports.default = require('./parse');\n".to_string(),
    );
    let finding = parse_finding("cjs-default-slot", &files, "parse")?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    Ok(())
}

/// The three-edge bound counts `require` edges like imports.
#[test]
fn the_chain_bound_counts_commonjs_edges() -> Result<(), String> {
    let relay = |target: &str| {
        format!("const next = require('{target}');\nmodule.exports = (glob) => next(glob);\n")
    };
    let within = with(
        with(package(), "lib/picomatch.js", relay("./relay")),
        "lib/relay.js",
        relay("./parse"),
    );
    assert_unknown_through_caller(
        "cjs-three-edges",
        &parse_finding("cjs-three-edges", &within, "parse")?,
    );
    let past = with(
        with(within, "lib/relay.js", relay("./last")),
        "lib/last.js",
        relay("./parse"),
    );
    let finding = parse_finding("cjs-four-edges", &past, "parse")?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    Ok(())
}
