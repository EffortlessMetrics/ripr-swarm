//! #17788: a member assignment whose right side is a function
//! (`module.exports = function pad(s, w, ch = ' ') {`,
//! `exports.pad = (s, w, ch = ' ') => {`) defines that function; it writes no
//! field a test observes. Its header line reads as the declared twin's
//! (`function pad(...) {` plus `module.exports = pad;`), so a changed default
//! that every related call fills is not credited by an exact-value oracle as a
//! field write. Real-repo origin: the plain-JavaScript sweep (#17743), where
//! `ch = ' '` -> `ch = '-'` read `exposed` while Jest passed.

use super::*;

const TEST: &str = "const pad = require('../src/k.js');\n\ntest('pads with explicit char', () => {\n  expect(pad('7', 3, '0')).toBe('007');\n});\n";
const OLD_HEADER: &str = "module.exports = function pad(str, width, ch = ' ') {";
const NEW_HEADER: &str = "module.exports = function pad(str, width, ch = '-') {";
const BODY: &str = "  return ch.repeat(Math.max(0, width - str.length)) + str;\n};\n";

/// Analyze `src/k.js` (`source` with `removed` replaced by `added` on `line`)
/// against one CommonJS test file; returns the finding on the changed line.
fn finding_at(
    label: &str,
    source: &str,
    line: usize,
    removed: &str,
    added: &str,
    test_source: &str,
) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/k.js"), &source.replacen(removed, added, 1))?;
    ts_write_file(&root.join("test/k.test.js"), test_source)?;
    let changed_line = |text: &str| crate::analysis::diff::ChangedLine {
        line,
        text: text.to_string(),
        new_side_line: line,
    };
    let changed = ChangedFile {
        path: PathBuf::from("src/k.js"),
        added_lines: vec![changed_line(added)],
        removed_lines: vec![changed_line(removed)],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == line)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

#[test]
fn exported_function_expression_header_is_not_a_field_write() -> Result<(), String> {
    let source = format!("{OLD_HEADER}\n{BODY}");
    let finding = finding_at("cjs-header-fn", &source, 1, OLD_HEADER, NEW_HEADER, TEST)?;
    assert_ne!(finding.probe.family, ProbeFamily::FieldConstruction);
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "every related call fills `ch`, so the changed default never runs"
    );
    Ok(())
}

#[test]
fn exported_function_header_reads_as_its_declared_twin() -> Result<(), String> {
    let assigned = finding_at(
        "cjs-header-twin-assigned",
        &format!("{OLD_HEADER}\n{BODY}"),
        1,
        OLD_HEADER,
        NEW_HEADER,
        TEST,
    )?;
    let old = "function pad(str, width, ch = ' ') {";
    let new = "function pad(str, width, ch = '-') {";
    let declared = finding_at(
        "cjs-header-twin-declared",
        &format!(
            "{old}\n  return ch.repeat(Math.max(0, width - str.length)) + str;\n}}\nmodule.exports = pad;\n"
        ),
        1,
        old,
        new,
        TEST,
    )?;
    assert_eq!(assigned.class, declared.class);
    assert_eq!(assigned.probe.family, declared.probe.family);
    Ok(())
}

#[test]
fn exported_block_arrow_header_is_not_a_field_write() -> Result<(), String> {
    let old = "exports.pad = (str, width, ch = ' ') => {";
    let new = "exports.pad = (str, width, ch = '-') => {";
    let test = "const { pad } = require('../src/k.js');\n\ntest('pads with explicit char', () => {\n  expect(pad('7', 3, '0')).toBe('007');\n});\n";
    let finding = finding_at(
        "cjs-header-arrow",
        &format!("{old}\n{BODY}"),
        1,
        old,
        new,
        test,
    )?;
    assert_ne!(finding.probe.family, ProbeFamily::FieldConstruction);
    assert_ne!(finding.class, ExposureClass::Exposed);
    Ok(())
}

/// Control: a changed returned value inside the assigned function's body is
/// still observed by the exact oracle.
#[test]
fn body_edit_under_an_exported_function_expression_stays_exposed() -> Result<(), String> {
    let old = "  return ch.repeat(Math.max(0, width - str.length)) + str;";
    let new = "  return str + ch.repeat(Math.max(0, width - str.length));";
    let finding = finding_at(
        "cjs-header-body",
        &format!("{OLD_HEADER}\n{BODY}"),
        2,
        old,
        new,
        TEST,
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn line_text_reads_an_assigned_function_header_as_a_declaration() {
    for header in [
        NEW_HEADER,
        "exports.range = function range(start, end, step = 1) {",
        "module.exports = async function load(path, opts = {}) {",
        "Foo.prototype.bar = function (a) {",
        "exports.pad = (str, width, ch = '-') => {",
        "module.exports.pad = async (str) => {",
    ] {
        let shape = classify_probe_shape_detail(header);
        assert_ne!(shape.family, ProbeFamily::FieldConstruction, "{header}");
        assert!(!shape.specific, "{header}");
    }
    // Plain value writes, and an arrow whose expression body is the value,
    // keep the field reading.
    for write in [
        "    this.count = next;",
        "module.exports.VERSION = '1.1';",
        "exports.handler = createHandler(options);",
        "exports.sum = (xs) => xs.reduce((a, b) => a + b, 0);",
        "obj.functionName = name;",
    ] {
        assert_eq!(
            classify_probe_shape_detail(write).family,
            ProbeFamily::FieldConstruction,
            "{write}"
        );
    }
}

/// Control: a body declaration under an assigned function keeps the field
/// reading the whole assignment gave it before #17788, so its exact-oracle
/// credit is unchanged; only the header lines read as a declaration.
#[test]
fn body_declaration_under_an_assigned_function_keeps_its_reading() -> Result<(), String> {
    let test = "const f = require('../src/k.js');\n\ntest('computes', () => {\n  expect(f(2)).toBe(7);\n});\n";
    for header in [
        "module.exports = function f(x) {",
        "module.exports = (x) => {",
    ] {
        let source = format!("{header}\n  const y = x * 3;\n  return y + 1;\n}};\n");
        let finding = finding_at(
            "cjs-header-body-declaration",
            &source,
            2,
            "  const y = x * 3;",
            "  const y = x * 4;",
            test,
        )?;
        assert_eq!(
            finding.probe.family,
            ProbeFamily::FieldConstruction,
            "{header}"
        );
        assert_eq!(finding.class, ExposureClass::Exposed, "{header}");
    }
    Ok(())
}

/// A chain does not create a new owner (#17148). Check the raw facts for
/// the top-level export and the actual finding under a supported owner.
#[test]
fn chained_default_header_keeps_the_owners_and_body_shapes() -> Result<(), String> {
    let old = "module.exports = exports = function pad(str, width, ch = ' ') {";
    let source =
        format!("{old}\n  const size = width - str.length;\n  return ch.repeat(size) + str;\n}};");
    let facts =
        extraction_cache::compute_file_facts(Path::new("k.js"), &source, Path::new("."), None)?;
    assert_eq!(facts.parse_error, None);
    assert!(facts.owners.is_empty());
    assert!(
        facts
            .phase_two
            .gap_shapes
            .iter()
            .any(|gap| gap.shape == "member-assigned function")
    );
    assert_eq!(facts.phase_two.probe_shape_for_line(1), None);
    assert_eq!(
        facts.phase_two.probe_shape_for_line(2).map(|s| &s.family),
        Some(&ProbeFamily::FieldConstruction)
    );
    assert_eq!(
        facts.phase_two.probe_shape_for_line(3).map(|s| &s.family),
        Some(&ProbeFamily::ReturnValue)
    );

    let test = "const install = require('../src/k.js');\n\ntest('installs', () => {\n  expect(install({})).toBe(true);\n});\n";
    for target in [
        "obj.pad",
        "obj.pad = obj.left = obj.alias",
        "obj.pad = obj.left=obj.alias",
    ] {
        let old = format!("  {target} = function pad(str, width, ch = ' ') {{");
        let source = format!(
            "function install(obj) {{\n{old}\n{BODY}  return true;\n}}\nmodule.exports = install;\n"
        );
        let finding = finding_at(
            "cjs-header-chain",
            &source,
            2,
            &old,
            &old.replace("' '", "'-'"),
            test,
        )?;
        assert_ne!(
            finding.probe.family,
            ProbeFamily::FieldConstruction,
            "{target}"
        );
        assert_eq!(finding.class, ExposureClass::InfectionUnknown, "{target}");
    }
    Ok(())
}

#[test]
fn block_arrow_header_starts_at_the_assigned_value() -> Result<(), String> {
    for (header, tail) in [
        (
            "module.exports = exports = function pad(str, width, ch = ' ') {",
            "};",
        ),
        ("exports.f = this.f = (a = make(')')) => {", "};"),
        ("exports.f = <T,>(a: T) => {", "};"),
        ("exports.f = async <T,>(a: T): Promise<T> => {", "};"),
        ("exports.f = async<T,>(a: T) => {", "};"),
        ("exports.f = async(x = 1) => {", "};"),
        ("exports.f = (x = 1): (() => number) => {", "};"),
        ("exports.f = (x = /[)]/) => {", "};"),
        ("exports.f = (x = /* ) */ 1) => {", "};"),
        ("exports.f = (item = <span />) => {", "};"),
        ("exports.f = x =>", "{ };"),
        ("exports.f = functionName => {", "};"),
        ("exports.f = async => {", "};"),
        ("exports.f = async (x) =>", "{ };"),
        ("exports.f = function f(x)", "{ };"),
    ] {
        let source = format!("{header}\n{tail}");
        let facts = extraction_cache::compute_file_facts(
            Path::new("k.tsx"),
            &source,
            Path::new("."),
            None,
        )?;
        assert_eq!(facts.parse_error, None, "{header}");
        assert_eq!(facts.phase_two.probe_shape_for_line(1), None, "{header}");
        assert_eq!(
            classify_probe_shape_detail(header),
            TypeScriptProbeShape::ambiguous_fallback(),
            "{header}"
        );
    }
    Ok(())
}

#[test]
fn callback_arguments_and_value_assignments_keep_the_field_shape() -> Result<(), String> {
    for (header, tail) in [
        ("exports.cb = register(x => {", "});"),
        ("this.timer = setTimeout(() => {", "}, 20);"),
        ("exports.cb = (register)(x => {", "});"),
        ("exports.cb = async(x => {", "});"),
        ("exports.cb = alias = register((x) => {", "});"),
        ("exports.cb = (x) => y => {", "};"),
        ("exports.cb = (x): Handler => y => {", "};"),
        ("exports.cb = alias ||= function f(x) {", "};"),
        ("exports.cb = alias = (x) => x + 1;", ""),
    ] {
        let source = format!("{header}\n{tail}");
        let facts =
            extraction_cache::compute_file_facts(Path::new("k.ts"), &source, Path::new("."), None)?;
        assert_eq!(facts.parse_error, None, "{header}");
        let shape = classify_probe_shape_detail(header);
        assert_eq!(shape.family, ProbeFamily::FieldConstruction, "{header}");
        assert_eq!(
            facts.phase_two.probe_shape_for_line(1),
            Some(&shape),
            "{header}"
        );
    }
    Ok(())
}
