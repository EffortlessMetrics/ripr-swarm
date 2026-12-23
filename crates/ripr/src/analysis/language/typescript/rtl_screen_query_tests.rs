//! #17571: Testing Library screen-query pins.

use super::*;

fn names_rebound(source: &str) -> bool {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::tsx()).parse();
    testing_library_names_rebound(&parsed.program, source)
}

#[test]
fn screen_query_reads_literal_text_queries_only() {
    let query = parse_screen_query("screen.getByText(\"9+\")");
    assert_eq!(
        query
            .as_ref()
            .map(|query| (query.name, query.text.as_str())),
        Some(("getByText", "9+"))
    );
    assert_eq!(
        parse_screen_query("screen.getByText('9+').textContent").map(|query| query.text),
        Some("9+".to_string())
    );
    assert_eq!(
        parse_screen_query("await screen.findByText(`count: 1`)").map(|query| query.text),
        Some("count: 1".to_string())
    );
    assert_eq!(
        parse_screen_query("screen.getByRole(\"button\", { name: \"Save\" })")
            .map(|query| query.text),
        Some("Save".to_string())
    );
    assert_eq!(
        parse_screen_query("getByText(\"9+\")").map(|query| query.receiver),
        Some(QueryReceiver::Bare)
    );
    // Regex, options, multi-element, nullable and element calls stay uncredited.
    for refused in [
        "screen.getByText(/9\\+/)",
        "screen.getByText(\"9+\", { exact: false })",
        "screen.getAllByRole(\"listitem\").length",
        "screen.queryByText(\"9+\")",
        "screen.getByRole(\"button\")",
        "screen.getByRole(\"button\", { name: /save/i })",
        "screen.getByText(\"9+\").closest(\"div\")",
        "screen.getByText(`${n}+`)",
        "screen.getByText(\"\")",
        "screen.findByText(\"9+\")",
    ] {
        assert_eq!(parse_screen_query(refused), None, "{refused}");
    }
}

#[test]
fn rendered_texts_skip_attribute_values() {
    assert_eq!(
        rendered_texts("  return <span className=\"pill\">{n > 9 ? \"9+\" : String(n)}</span>;"),
        Some(vec!["9+".to_string()])
    );
    assert_eq!(
        rendered_texts("  return <b>Sold out</b>;"),
        Some(vec!["Sold out".to_string()])
    );
    // An unreadable literal leaves the line's texts unknown, not empty.
    assert_eq!(rendered_texts("  return <b>{`${n}+`}</b>;"), None);
    assert_eq!(rendered_texts("  return <b>Don't</b>;"), None);
    // Two copies on the old line, one on the new: still rendered after the
    // edit, so the count change alone is not a removal.
    assert_eq!(
        rendered_texts("  return <b>{n > 99 ? \"9+\" : n > 9 ? \"9+\" : String(n)}</b>;")
            .map(|texts| texts.len()),
        Some(2)
    );
}

#[test]
fn render_destructure_names_the_query() {
    assert!(destructured_from_render(
        "const { getByText, container } = render(<Badge n={10} />);",
        "getByText"
    ));
    assert!(!destructured_from_render(
        "const { container } = render(<Badge n={10} />);",
        "getByText"
    ));
}

const BADGE: &str = "export function Badge({ n }: { n: number }) {\n  return <span>{n > 9 ? \"10+\" : String(n)}</span>;\n}\n";
const OLD_LINE: &str = "  return <span>{n > 9 ? \"9+\" : String(n)}</span>;";

fn badge_finding(test_source: &str) -> Result<Finding, String> {
    badge_finding_for(BADGE, OLD_LINE, "\"10+\"", test_source)
}

fn badge_finding_for(
    badge: &str,
    old_line: &str,
    new_marker: &str,
    test_source: &str,
) -> Result<Finding, String> {
    let owners = extract_owners(Path::new("src/Badge.tsx"), badge);
    assert_eq!(owners.len(), 1, "fixture must contain the Badge component");
    let tests = extract_tests(Path::new("src/Badge.test.tsx"), test_source);
    assert!(!tests.is_empty(), "fixture must register its test");
    let line_text = badge.lines().nth(1).unwrap_or_default();
    assert!(
        line_text.contains(new_marker),
        "fixture line must be the edited return"
    );
    // The CLI classifies a changed line with the AST probe shape of the
    // parsed file (#11250); line text alone reads `n > 9 ?` as a predicate.
    let facts = super::super::extraction_cache::compute_file_facts(
        Path::new("src/Badge.tsx"),
        badge,
        Path::new("."),
        None,
    )?;
    let ast_shape = facts.phase_two.probe_shape_for_line(2).cloned();
    assert!(
        ast_shape
            .as_ref()
            .is_some_and(|shape| shape.family == ProbeFamily::ReturnValue),
        "fixture line must parse as a returned value: {ast_shape:?}"
    );
    let owner = &owners[0];
    let context = owner_line_context(
        owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        &RelationIndex::empty(),
        None,
    );
    classify_resolved_owner(
        Path::new("src/Badge.tsx"),
        2,
        line_text,
        Some(old_line),
        owner,
        &owners,
        &context,
        &tests,
        None,
        None,
        &ReExportIndex::empty(),
        None,
        None,
        ast_shape,
    )
    .ok_or_else(|| "fixture must produce a finding".to_string())
}

fn rtl_test(body: &str) -> String {
    format!(
        "import {{ render, screen }} from \"@testing-library/react\";\nimport {{ expect, test }} from \"vitest\";\nimport {{ Badge }} from \"./Badge\";\n\ntest(\"badge\", () => {{\n{body}\n}});\n"
    )
}

#[test]
fn get_by_text_on_the_changed_literal_reads_exposed() -> Result<(), String> {
    for body in [
        "  render(<Badge n={10} />);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();",
        "  render(<Badge n={10} />);\n  expect(screen.getByText(\"9+\").textContent).toBe(\"9+\");",
    ] {
        let finding = badge_finding(&rtl_test(body))?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{body}: {finding:?}");
    }
    Ok(())
}

#[test]
fn get_by_text_on_another_arm_does_not_read_exposed() -> Result<(), String> {
    for body in [
        // The `String(n)` arm: "3" is not a text the edit moves.
        "  render(<Badge n={3} />);\n  expect(screen.getByText(\"3\")).toBeInTheDocument();",
        "  render(<Badge n={3} />);\n  expect(screen.getByText(\"3\").textContent).toBe(\"3\");",
        // A regex query matches more than the literal.
        "  render(<Badge n={10} />);\n  expect(screen.getByText(/\\+/)).toBeInTheDocument();",
        // The test renders the literal itself next to the component.
        "  render(<><Badge n={3} /><b>9+</b></>);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();",
        // A prop object the test builds can render the literal on both sides.
        "  const props = { n: 3, label: \"9+\" };\n  render(<Badge {...props} />);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();",
        // A count of list items says nothing about the text.
        "  render(<Badge n={10} />);\n  expect(screen.getAllByRole(\"listitem\")).toHaveLength(1);",
    ] {
        let finding = badge_finding(&rtl_test(body))?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{body}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn get_by_text_on_a_literal_still_rendered_after_the_edit_does_not_read_exposed()
-> Result<(), String> {
    // Old: both upper arms render "9+"; new: only the `n > 99` arm does. For
    // `n={100}` the query finds "9+" on both sides of the edit.
    let badge = "export function Badge({ n }: { n: number }) {\n  return <span>{n > 99 ? \"9+\" : n > 9 ? \"10+\" : String(n)}</span>;\n}\n";
    let old_line = "  return <span>{n > 99 ? \"9+\" : n > 9 ? \"9+\" : String(n)}</span>;";
    let body =
        "  render(<Badge n={100} />);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();";
    let finding = badge_finding_for(badge, old_line, "\"10+\"", &rtl_test(body))?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn unawaited_find_by_text_does_not_read_exposed() -> Result<(), String> {
    let body = "  render(<Badge n={10} />);\n  expect(screen.findByText(\"9+\")).toBeTruthy();";
    let finding = badge_finding(&rtl_test(body))?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn line_skeleton_blanks_only_rendered_text() {
    let skeleton = |line: &str| scan_line(line).map(|scan| scan.skeleton);
    assert_eq!(
        skeleton(OLD_LINE),
        skeleton(BADGE.lines().nth(1).unwrap_or_default())
    );
    assert_ne!(
        skeleton("  return <button>Save</button>;"),
        skeleton("  return <button aria-label=\"Save\">Submit</button>;")
    );
    assert_ne!(
        skeleton("  return <button>Save</button>;"),
        skeleton("  return <button aria-label={LABEL}>Submit</button>;")
    );
}

#[test]
fn render_trees_admit_only_the_owner_and_bare_dom_wrappers() {
    for admitted in [
        "<Badge n={10} />",
        "<Badge n={10} label=\"x\" on={true} off={null} />",
        "\n    <div>\n      <Badge n={-1.5} />\n    </div>\n  ",
        "<><Badge n={10} /></>",
        "<Badge n={10}><span /></Badge>",
        "\n    <div>\n      <Badge n={10} />\n    </div>,\n  ",
    ] {
        assert!(jsx_tree_is_owner_only(admitted, "Badge"), "{admitted}");
    }
    for refused in [
        "<div><Badge n={3} /><Legend /></div>",
        "<Badge n={3} />, { wrapper: Wrapper }",
        "<Badge n={3} label={PLUS} />",
        "<Badge {...props} />",
        "<Badge n={3} render={() => \"9+\"} />",
        "<Badge n={3} icon={<b>9+</b>} />",
        "<div className=\"x\"><Badge n={3} /></div>",
        "<section aria-label={TITLE}><Badge n={3} /></section>",
        "<div><Badge n={3} />9+</div>",
        "<div><Badge n={3} />{label}</div>",
        "<motion.div><Badge n={3} /></motion.div>",
        "ui",
    ] {
        assert!(!jsx_tree_is_owner_only(refused, "Badge"), "{refused}");
    }
    assert!(render_trees_are_owner_only(
        "render(<Badge n={10} />);\nrerender(<Badge n={11} />);",
        "Badge"
    ));
    assert!(!render_trees_are_owner_only(
        "renderWithProviders(<Badge n={10} />);",
        "Badge"
    ));
    assert!(!render_trees_are_owner_only(
        "render(<Badge n={10} />);\nrender(<Legend />);",
        "Badge"
    ));
    assert!(!render_trees_are_owner_only("expect(1).toBe(1);", "Badge"));
}

#[test]
fn owner_child_components_are_detected_but_generics_are_not() {
    assert!(renders_other_component(
        "function Badge() {\n  return <span><Legend />{x}</span>;\n}",
        "Badge"
    ));
    assert!(renders_other_component(
        "function Badge() {\n  return <motion.span>{x}</motion.span>;\n}",
        "Badge"
    ));
    assert!(!renders_other_component(
        "function Badge() {\n  const [n] = useState<Count>(0);\n  return <span>{n}</span>;\n}",
        "Badge"
    ));
}

#[test]
fn a_render_outside_the_test_bodies_marks_the_file() {
    let hooked = format!(
        "{}beforeEach(() => {{ render(<Legend />); }});\n",
        rtl_test(
            "  render(<Badge n={10} />);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();"
        )
    );
    let tests = extract_tests(Path::new("src/Badge.test.tsx"), &hooked);
    assert!(!tests.is_empty(), "fixture must register its test");
    assert!(tests.iter().all(|test| test.screen_query_unsafe_in_file));
    let plain = rtl_test(
        "  render(<Badge n={10} />);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();",
    );
    let tests = extract_tests(Path::new("src/Badge.test.tsx"), &plain);
    assert!(!tests.is_empty(), "fixture must register its test");
    assert!(tests.iter().all(|test| !test.screen_query_unsafe_in_file));
}

#[test]
fn owner_only_renders_with_dom_wrappers_still_read_exposed() -> Result<(), String> {
    for body in [
        "  render(\n    <div>\n      <Badge n={10} />\n    </div>\n  );\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();",
        "  const { rerender } = render(<Badge n={11} />);\n  rerender(<Badge n={10} />);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();",
    ] {
        let finding = badge_finding(&rtl_test(body))?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{body}: {finding:?}");
    }
    Ok(())
}

/// #18212 review: each shape below read `exposed` on the first candidate
/// although a real vitest run passes on the old source, the new source and a
/// mutant of the changed line.
#[test]
fn text_supplied_outside_the_changed_arm_does_not_read_exposed() -> Result<(), String> {
    // A sibling component in the rendered tree renders the literal.
    for body in [
        "  render(<div><Badge n={3} /><Legend /></div>);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();",
        "  render(<Badge n={3} />, { wrapper: ({ children }) => <><Legend />{children}</> });\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();",
        "  renderWithLegend(<Badge n={3} />);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();",
        "  render(<Badge n={3} label={PLUS} />);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();",
    ] {
        let finding = badge_finding(&rtl_test(body))?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{body}: {finding:?}"
        );
    }
    // A setup hook renders the literal before the test body runs.
    let hooked = format!(
        "{}beforeEach(() => {{ render(<Legend />); }});\n",
        rtl_test(
            "  render(<Badge n={3} />);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();"
        )
    );
    let finding = badge_finding(&hooked)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    // A child component of the owner renders the literal.
    let badge = "export function Badge({ n }: { n: number }) {\n  return <span><Legend />{n > 9 ? \"10+\" : String(n)}</span>;\n}\n";
    let old_line = "  return <span><Legend />{n > 9 ? \"9+\" : String(n)}</span>;";
    let body =
        "  render(<Badge n={3} />);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();";
    let finding = badge_finding_for(badge, old_line, "\"10+\"", &rtl_test(body))?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn an_accessible_name_from_an_attribute_does_not_read_exposed() -> Result<(), String> {
    let body = "  render(<Badge n={10} />);\n  expect(screen.getByRole(\"button\", { name: \"Save\" })).toBeInTheDocument();";
    for new_line in [
        "  return <button aria-label=\"Save\">Submit</button>;",
        "  return <button aria-label={LABEL}>Submit</button>;",
    ] {
        let badge = format!("export function Badge({{ n }}: {{ n: number }}) {{\n{new_line}\n}}\n");
        let finding = badge_finding_for(
            &badge,
            "  return <button>Save</button>;",
            "Submit",
            &rtl_test(body),
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{new_line}: {finding:?}"
        );
    }
    // The text-only edit of the same button still reads exposed.
    let badge =
        "export function Badge({ n }: { n: number }) {\n  return <button>Submit</button>;\n}\n";
    let finding = badge_finding_for(
        badge,
        "  return <button>Save</button>;",
        "Submit",
        &rtl_test(body),
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn an_unreadable_literal_on_either_line_does_not_read_exposed() -> Result<(), String> {
    // Graphite on #18212: the new line's template literal made its texts
    // read as "none", so "9+" looked removed although it still renders.
    let badge = "export function Badge({ n }: { n: number }) {\n  return <span>{n > 9 ? \"9+\" : `${n}`}</span>;\n}\n";
    let old_line = "  return <span>{n > 9 ? \"9+\" : \"small\"}</span>;";
    let body =
        "  render(<Badge n={10} />);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();";
    let finding = badge_finding_for(badge, old_line, "`${n}`", &rtl_test(body))?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn arm_selection_evaluates_literal_props() {
    use arm::{JsValue, Props, literal_arm_selected};
    let props = |n: f64| Props::from([("n".to_string(), JsValue::Num(n))]);
    let owner = "function Badge({ n }: { n: number }) {\n  return x;\n}";
    let selected =
        |old: &str, new: &str, props: &[Props]| literal_arm_selected(old, new, "9+", props, owner);
    let old = "  return <span>{n > 99 ? \"lots\" : n > 9 ? \"9+\" : \"few\"}</span>;";
    let new = "  return <span>{n > 99 ? \"lots\" : n > 9 ? \"10+\" : \"few\"}</span>;";
    assert!(selected(old, new, &[props(10.0)]));
    assert!(!selected(old, new, &[props(3.0)]));
    assert!(!selected(old, new, &[props(100.0)]));
    // Every rendered owner must select the arm.
    assert!(!selected(old, new, &[props(10.0), props(3.0)]));
    // A missing prop, a default value or a reassignment leaves it undecided.
    assert!(!selected(old, new, &[Props::new()]));
    let defaulted = "function Badge({ n = 10 }: { n?: number }) {\n  return x;\n}";
    assert!(!literal_arm_selected(
        old,
        new,
        "9+",
        &[props(10.0)],
        defaulted
    ));
    let reassigned = "function Badge({ n }: { n: number }) {\n  n = n * 2;\n  return x;\n}";
    assert!(!literal_arm_selected(
        old,
        new,
        "9+",
        &[props(10.0)],
        reassigned
    ));
    // An opaque arm the props select on the other side may render the text.
    let opaque_old = "  return <span>{n > 9 ? \"9+\" : String(n)}</span>;";
    let opaque_new = "  return <span>{n > 9 ? \"10+\" : String(n)}</span>;";
    assert!(selected(opaque_old, opaque_new, &[props(10.0)]));
    assert!(!selected(opaque_old, opaque_new, &[props(9.0)]));
    // `&&` renders nothing when false; a numeric zero would render "0".
    let and_old = "  return <span>{n > 9 && \"9+\"}</span>;";
    let and_new = "  return <span>{n > 9 && \"10+\"}</span>;";
    assert!(selected(and_old, and_new, &[props(10.0)]));
    assert!(!selected(
        "  return <span>{n && \"9+\"}</span>;",
        "  return <span>{n && \"10+\"}</span>;",
        &[props(0.0)]
    ));
    // A line inside a multi-line expression shows no condition to decide.
    assert!(!selected("    ? \"9+\"", "    ? \"10+\"", &[props(10.0)]));
    // Plain JSX text needs no condition.
    let (save, submit) = ("  return <b>Save</b>;", "  return <b>Submit</b>;");
    assert!(literal_arm_selected(
        save,
        submit,
        "Save",
        &[Props::new()],
        owner
    ));
}

/// #18729 review 6280290294: another arm on the changed line renders the
/// queried text while the test's props skip the changed arm. Each shape read
/// `exposed` on 00382fed although a real vitest run passes on the old source,
/// the new source and a mutant of the changed literal.
#[test]
fn another_arm_that_can_render_the_text_does_not_read_exposed() -> Result<(), String> {
    for (old_line, new_line, n) in [
        (
            "  return <span>{n > 9 ? \"9+\" : n === 3 ? MAX : String(n)}</span>;",
            "  return <span>{n > 9 ? \"10+\" : n === 3 ? MAX : String(n)}</span>;",
            3,
        ),
        (
            "  return <span>{n > 9 ? \"9+\" : n + \"+\"}</span>;",
            "  return <span>{n > 9 ? \"10+\" : n + \"+\"}</span>;",
            9,
        ),
        (
            "  return <span>{n > 9 ? \"9+\" : label(n)}</span>;",
            "  return <span>{n > 9 ? \"10+\" : label(n)}</span>;",
            7,
        ),
    ] {
        let badge = format!("export function Badge({{ n }}: {{ n: number }}) {{\n{new_line}\n}}\n");
        let body = format!(
            "  render(<Badge n={{{n}}} />);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();"
        );
        let finding = badge_finding_for(&badge, old_line, "\"10+\"", &rtl_test(&body))?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{new_line}: {finding:?}"
        );
    }
    // The same helper-call line reads exposed when the props take the arm.
    let badge = "export function Badge({ n }: { n: number }) {\n  return <span>{n > 9 ? \"10+\" : label(n)}</span>;\n}\n";
    let body =
        "  render(<Badge n={10} />);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();";
    let finding = badge_finding_for(
        badge,
        "  return <span>{n > 9 ? \"9+\" : label(n)}</span>;",
        "\"10+\"",
        &rtl_test(body),
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// CodeRabbit on #18729 (5e9369c4): four more shapes where the query finds
/// its text on both sides of the edit. Each must stay weakly exposed.
#[test]
fn a_prop_write_a_shadowed_screen_or_a_non_text_source_does_not_read_exposed() -> Result<(), String>
{
    let old_line = "  return <span>{n > 9 ? \"9+\" : String(n)}</span>;";
    let new_line = "  return <span>{n > 9 ? \"10+\" : String(n)}</span>;";
    let query = "  expect(screen.getByText(\"9+\")).toBeInTheDocument();";
    // A write to the prop before the return (`n >>= 1` turns 18 into 9;
    // `[n] = [9]` rebinds it) moves the test off the changed arm: with 18
    // read statically the `"9+"` arm looks selected, but at runtime `n` is 9
    // and `n + "+"` renders "9+" on both sides of the edit.
    let old_plus = "  return <span>{n > 9 ? \"9+\" : n + \"+\"}</span>;";
    let new_plus = "  return <span>{n > 9 ? \"10+\" : n + \"+\"}</span>;";
    for write in ["n >>= 1;", "[n] = [9];"] {
        let badge =
            format!("export function Badge({{ n }}: {{ n: number }}) {{ {write}\n{new_plus}\n}}\n");
        let body = format!("  render(<Badge n={{18}} />);\n{query}");
        let finding = badge_finding_for(&badge, old_plus, "\"10+\"", &rtl_test(&body))?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{write}: {finding:?}"
        );
    }
    let badge = format!("export function Badge({{ n }}: {{ n: number }}) {{\n{new_line}\n}}\n");
    // A local `screen` shadows the Testing Library import.
    let body = format!(
        "  const screen = {{ getByText: (_t: string) => document.body }};\n  render(<Badge n={{10}} />);\n{query}"
    );
    let finding = badge_finding_for(&badge, old_line, "\"10+\"", &rtl_test(&body))?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    // The unshadowed import still reads exposed, comments naming both aside.
    let body = format!(
        "  // render the badge, then read the screen\n  render(<Badge n={{10}} />);\n{query}"
    );
    let finding = badge_finding_for(&badge, old_line, "\"10+\"", &rtl_test(&body))?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    // An accessible name whose whitespace collapses to the queried name.
    let body = "  render(<Badge n={10} />);\n  expect(screen.getByRole(\"button\", { name: \"Save now\" })).toBeInTheDocument();";
    let badge = "export function Badge({ n }: { n: number }) {\n  return <button aria-label=\"Save  now\">Continue</button>;\n}\n";
    let finding = badge_finding_for(
        badge,
        "  return <button aria-label=\"Save  now\">Save now</button>;",
        "Continue",
        &rtl_test(body),
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    // A literal in an attribute expression is not rendered text.
    let badge = "export function Badge({ n }: { n: number }) {\n  return <span data-status={\"10+\"}>9{\"+\"}</span>;\n}\n";
    let finding = badge_finding_for(
        badge,
        "  return <span data-status={\"9+\"}>9{\"+\"}</span>;",
        "\"10+\"",
        &rtl_test(&format!("  render(<Badge n={{10}} />);\n{query}")),
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn the_scanner_skips_attribute_expressions_and_screen_reads_members() {
    let texts = |line: &str| scan_line(line).map(|scan| scan.texts);
    assert_eq!(
        texts("  return <span data-status={\"9+\"}>9{\"+\"}</span>;"),
        Some(vec!["9".to_string(), "+".to_string()])
    );
    assert_eq!(
        texts("  return <span>{n > 9 ? \"9+\" : \"few\"}</span>;"),
        Some(vec!["9+".to_string(), "few".to_string()])
    );
    assert!(!names_rebound(
        "import {\n  render,\n  screen,\n} from \"@testing-library/react\";\ntest(\"shows on screen\", () => {\n  render(<Badge />);\n  screen.getByText(\"x\");\n});\n"
    ));
    // Comments never bind: a reviewer note on #18729 found `// render the
    // badge` withholding credit for the whole file.
    assert!(!names_rebound(
        "// render the badge and check it shows on screen\n/* screen\n   render */\ntest(\"x\", () => {\n  render(<Badge />); // then render again\n  screen.getByText(\"x\");\n});\n"
    ));
    // CodeRabbit on #18729 (c5c02a4a): code after an import on the same line
    // is still scanned, and an unrecognised import form stops the skipping.
    assert!(names_rebound(
        "import { render, screen } from \"@testing-library/react\"; describe(\"b\", () => { const screen = {};\n});\n"
    ));
    assert!(names_rebound(
        "import x = require(\"y\");\nconst screen = {};\n"
    ));
    assert!(names_rebound(
        "import \"./setup\"; const render = () => null;\n"
    ));
    // Sibling rebinding shapes, each outside the test body.
    for rebinding in [
        "export const screen = {};",
        "let screen = {};",
        "var render = () => null;",
        "function screen() {}",
        "class render {}",
        "const { screen } = helpers;",
        "const [render] = helpers;",
        "try { x(); } catch (screen) {}",
        "const a = 1; const screen = {};",
        "screen.getByText = () => document.body;",
        "screen.getByText ||= () => document.body;",
        "Object.assign(screen, { getByText: () => document.body });",
        "vi.mock(\"@testing-library/react\", () => ({}));",
        "jest.mock('@testing-library/react');",
    ] {
        assert!(
            names_rebound(&format!(
                "import {{ render, screen }} from \"@testing-library/react\";\n{rebinding}\n"
            )),
            "{rebinding}"
        );
    }
    assert!(!names_rebound(
        "import { render, screen } from \"@testing-library/react\";\nexpect(screen.getByText(\"x\") == null).toBe(false);\nconst f = () => screen.getByText(\"x\");\n"
    ));
    assert!(names_rebound(
        "describe(\"badge\", () => {\n  const screen = { getByText: () => document.body };\n});\n"
    ));
    assert!(names_rebound(
        "vi.mock(\"@testing-library/react\", () => ({ screen: {} }));\n"
    ));
    let screen = |body: &str| rebound_in_body(body, "screen", '.');
    assert!(!screen("  expect(screen.getByText(\"x\")).toBeTruthy();"));
    assert!(screen("  const screen = within(el);"));
    assert!(screen("  ({ screen } = helpers);"));
    assert!(!rebound_in_body(
        "  render(<Badge n={10} />);",
        "render",
        '('
    ));
    assert!(rebound_in_body(
        "  const render = renderWithTheme;",
        "render",
        '('
    ));
}

/// Graphite on #18729 (b39b61e3): a project `render` can wrap the tree in
/// providers that render the queried text, so only Testing Library's own
/// `render`, unaliased and unshadowed, earns the credit.
#[test]
fn a_render_that_is_not_testing_librarys_does_not_read_exposed() -> Result<(), String> {
    let badge = "export function Badge({ n }: { n: number }) {\n  return <span>{n > 9 ? \"10+\" : String(n)}</span>;\n}\n";
    let old_line = "  return <span>{n > 9 ? \"9+\" : String(n)}</span>;";
    let query = "  expect(screen.getByText(\"9+\")).toBeInTheDocument();";
    let tl = "import { render, screen } from \"@testing-library/react\";\n";
    for (imports, render) in [
        (
            "import { screen } from \"@testing-library/react\";\nimport { render } from \"../test-utils\";\n",
            "  render(<Badge n={10} />);",
        ),
        (
            "import { render as r, screen } from \"@testing-library/react\";\nimport { render } from \"../test-utils\";\n",
            "  render(<Badge n={10} />);",
        ),
        (
            tl,
            "  const render = renderWithTheme;\n  render(<Badge n={10} />);",
        ),
        (
            tl,
            "  render(<Badge n={11} />);\n  rerender(<Badge n={10} />);",
        ),
    ] {
        let source = format!(
            "{imports}import {{ expect, test }} from \"vitest\";\nimport {{ Badge }} from \"./Badge\";\n\ntest(\"badge\", () => {{\n{render}\n{query}\n}});\n"
        );
        let finding = badge_finding_for(badge, old_line, "\"10+\"", &source)?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{render}: {finding:?}"
        );
    }
    Ok(())
}

/// CodeRabbit on #18729 (b39b61e3): an enclosing `describe` callback can
/// shadow `screen`, and the test body alone does not show it.
#[test]
fn a_screen_shadowed_by_an_enclosing_scope_does_not_read_exposed() -> Result<(), String> {
    let badge = "export function Badge({ n }: { n: number }) {\n  return <span>{n > 9 ? \"10+\" : String(n)}</span>;\n}\n";
    let old_line = "  return <span>{n > 9 ? \"9+\" : String(n)}</span>;";
    let source = "import { render, screen } from \"@testing-library/react\";\nimport { describe, expect, test } from \"vitest\";\nimport { Badge } from \"./Badge\";\n\ndescribe(\"badge\", () => {\n  const screen = { getByText: (_t: string) => document.body };\n\n  test(\"renders\", () => {\n    render(<Badge n={10} />);\n    expect(screen.getByText(\"9+\")).toBeInTheDocument();\n  });\n});\n";
    let finding = badge_finding_for(badge, old_line, "\"10+\"", source)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    // The same describe without the shadow, with comments that name both,
    // still reads exposed.
    let source = source.replace(
        "  const screen = { getByText: (_t: string) => document.body };\n",
        "  // render the badge, then read it off the screen\n  /* render screen */\n",
    );
    let finding = badge_finding_for(badge, old_line, "\"10+\"", &source)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// CodeRabbit on #18729 (c5c02a4a): JSX decodes character references, so
/// `aria-label="Save&#32;now"` still names the button "Save now" and
/// `9&#43;` still renders "9+".
#[test]
fn a_character_reference_on_the_line_does_not_read_exposed() -> Result<(), String> {
    assert!(has_character_reference("aria-label=\"Save&#32;now\""));
    assert!(has_character_reference("<b>9&#x2B;</b>"));
    assert!(has_character_reference("<b>a &amp; b</b>"));
    assert!(!has_character_reference("{ok && <b>9+</b>}"));
    let body = "  render(<Badge n={10} />);\n  expect(screen.getByRole(\"button\", { name: \"Save now\" })).toBeInTheDocument();";
    let badge = "export function Badge({ n }: { n: number }) {\n  return <button aria-label=\"Save&#32;now\">Continue</button>;\n}\n";
    let finding = badge_finding_for(
        badge,
        "  return <button aria-label=\"Save&#32;now\">Save now</button>;",
        "Continue",
        &rtl_test(body),
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    let body =
        "  render(<Badge n={10} />);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();";
    let badge = "export function Badge({ n }: { n: number }) {\n  return <b>9&#43;</b>;\n}\n";
    let finding = badge_finding_for(badge, "  return <b>9+</b>;", "&#43;", &rtl_test(body))?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

const BUMPED: &str = "export function Badge({ n }: { n: number }) {\n  return <span>{n > 9 ? \"10+\" : String(n)}</span>;\n}\n";
const BUMPED_OLD: &str = "  return <span>{n > 9 ? \"9+\" : String(n)}</span>;";

/// CodeRabbit on #18729 (8b9db9b9): an assertion the test can skip
/// observes nothing on that run, so only a top-level, unconditional
/// assertion of the test callback earns the credit.
#[test]
fn an_assertion_the_test_can_skip_does_not_read_exposed() -> Result<(), String> {
    let query = "expect(screen.getByText(\"9+\")).toBeInTheDocument();";
    for body in [
        format!(
            "  render(<Badge n={{10}} />);\n  if (process.env.RIPR_ASSERT === \"1\") {{\n    {query}\n  }}"
        ),
        format!("  render(<Badge n={{10}} />);\n  if (flag)\n    {query}"),
        format!("  render(<Badge n={{10}} />);\n  flag &&\n    {query}"),
        format!("  render(<Badge n={{10}} />);\n  flag && {query}"),
        format!("  render(<Badge n={{10}} />);\n  if (!flag) return;\n  {query}"),
        format!("  render(<Badge n={{10}} />);\n  for (const _ of items) {{\n    {query}\n  }}"),
        format!("  render(<Badge n={{10}} />);\n  try {{\n    {query}\n  }} catch {{}}"),
        format!("  render(<Badge n={{10}} />);\n  items.forEach(() => {{\n    {query}\n  }});"),
        format!("  render(<Badge n={{10}} />);\n  return;\n  {query}"),
        format!(
            "  render(<Badge n={{10}} />);\n  if (/}}/.test(process.env.RIPR_ASSERT ?? \"\")) {{\n    {query}\n  }}"
        ),
        format!(
            "  render(<Badge n={{10}} />);\n  if (/>}}</.test(process.env.RIPR_ASSERT ?? \"\")) {{\n    {query}\n  }}"
        ),
        format!("  render(<Badge n={{10}} />);\n  if (0</Name><b}}/>0) {{\n    {query}\n  }}"),
    ] {
        let finding = badge_finding_for(BUMPED, BUMPED_OLD, "\"10+\"", &rtl_test(&body))?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{body}: {finding:?}"
        );
    }
    // The same assertion at the top level, after a returning arrow
    // that nothing calls, still reads exposed.
    for body in [
        format!("  render(<Badge n={{10}} />);\n  {query}"),
        format!("  const f = () => {{ return 1; }};\n  render(<Badge n={{10}} />);\n  {query}"),
    ] {
        let finding = badge_finding_for(BUMPED, BUMPED_OLD, "\"10+\"", &rtl_test(&body))?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{body}: {finding:?}");
    }
    Ok(())
}

/// CodeRabbit on #18729 (8b9db9b9): `undefined` is an identifier a module
/// or local binding can set, and a quoted JSX prop is decoded before the
/// owner sees it, so neither decides an arm.
#[test]
fn an_undefined_binding_or_an_encoded_prop_does_not_read_exposed() -> Result<(), String> {
    let query = "  expect(screen.getByText(\"9+\")).toBeInTheDocument();";
    assert_eq!(arm::JsValue::literal("undefined"), None);
    let badge = "export function Badge({ n }: { n: number }) {\n  return <span>{undefined ? 9 + \"+\" : \"10+\"}</span>;\n}\n";
    let finding = badge_finding_for(
        badge,
        "  return <span>{undefined ? 9 + \"+\" : \"9+\"}</span>;",
        "\"10+\"",
        &rtl_test(&format!("  render(<Badge n={{10}} />);\n{query}")),
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    let badge = "export function Badge({ n }: { n?: number }) {\n  return <span>{n === undefined ? 9 + \"+\" : \"10+\"}</span>;\n}\n";
    let finding = badge_finding_for(
        badge,
        "  return <span>{n === undefined ? 9 + \"+\" : \"9+\"}</span>;",
        "\"10+\"",
        &rtl_test(&format!("  render(<Badge n={{undefined}} />);\n{query}")),
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    let badge = "export function Badge({ n }: { n: string }) {\n  return <span>{n === \"10\" ? 9 + \"+\" : \"10+\"}</span>;\n}\n";
    let old_line = "  return <span>{n === \"10\" ? 9 + \"+\" : \"9+\"}</span>;";
    let finding = badge_finding_for(
        badge,
        old_line,
        "\"10+\"",
        &rtl_test(&format!("  render(<Badge n=\"&#49;0\" />);\n{query}")),
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    // A plain quoted prop that skips the arithmetic arm still reads exposed.
    let finding = badge_finding_for(
        badge,
        old_line,
        "\"10+\"",
        &rtl_test(&format!("  render(<Badge n=\"11\" />);\n{query}")),
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// CodeRabbit on #18729 (8b9db9b9): a `let` destructure of a query can be
/// reassigned before the assertion calls it.
#[test]
fn a_reassigned_destructured_query_does_not_read_exposed() -> Result<(), String> {
    let call = "  expect(getByText(\"9+\")).toBeInTheDocument();";
    for (binding, exposed) in [
        (
            "  let { getByText } = render(<Badge n={10} />);\n  getByText = (() => document.body) as any;",
            false,
        ),
        (
            "  const { getByText } = render(<Badge n={10} />);\n  {\n    const getByText = (_t: string) => document.body;\n  }",
            false,
        ),
        ("  const { getByText } = render(<Badge n={10} />);", true),
    ] {
        let finding = badge_finding_for(
            BUMPED,
            BUMPED_OLD,
            "\"10+\"",
            &rtl_test(&format!("{binding}\n{call}")),
        )?;
        let expected = if exposed {
            ExposureClass::Exposed
        } else {
            ExposureClass::WeaklyExposed
        };
        assert_eq!(finding.class, expected, "{binding}: {finding:?}");
    }
    Ok(())
}

/// CodeRabbit on #18729 (8b9db9b9): Testing Library matches an element's
/// own text nodes joined, so text split across pieces renders the literal
/// without spelling it, and `aria-labelledby` assembles a name from other
/// elements.
#[test]
fn joined_text_or_a_labelledby_name_does_not_read_exposed() -> Result<(), String> {
    for (returned, joined) in [
        (
            "<><span>9+{\" items\"}</span><span>9{\"+\"}</span></>",
            true,
        ),
        ("<p>9<b>x</b>+</p>", true),
        ("<span>{a} {b}</span>", true),
        ("<p><b>Name:</b> {name}</p>", true),
        ("<p><b>x</b>{n > 9 ? \"9\" : \"8\"}{\"+\"}</p>", true),
        ("<p><b>x</b>9<i />+</p>", true),
        ("<span>{n > 9 ? \"10+\" : String(n)}</span>", false),
        (
            "<div className=\"x\">\n<b>Sold out</b>\n<em>{n > 9 ? \"many\" : \"few\"}</em>\n</div>",
            false,
        ),
    ] {
        let owner = format!("function B({{ n }}) {{ return {returned}; }}");
        assert_eq!(owner_text_is_fragmented(&owner), joined, "{returned}");
    }
    assert!(owner_text_is_fragmented("function B( {"));
    let query = "  expect(screen.getByText(\"9+\")).toBeInTheDocument();";
    let badge = "export function Badge({ n }: { n: number }) {\n  return <><span>10+{\" items\"}</span><span>9{\"+\"}</span></>;\n}\n";
    let finding = badge_finding_for(
        badge,
        "  return <><span>9+{\" items\"}</span><span>9{\"+\"}</span></>;",
        "10+",
        &rtl_test(&format!("  render(<Badge n={{10}} />);\n{query}")),
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    let badge = "export function Badge({ n }: { n: number }) {\n  return <><span id=\"verb\">Save</span><span id=\"when\">now</span><button aria-labelledby=\"verb when\">Continue</button></>;\n}\n";
    let finding = badge_finding_for(
        badge,
        "  return <><span id=\"verb\">Save</span><span id=\"when\">now</span><button aria-labelledby=\"verb when\">Save now</button></>;",
        "Continue",
        &rtl_test(
            "  render(<Badge n={10} />);\n  expect(screen.getByRole(\"button\", { name: \"Save now\" })).toBeInTheDocument();",
        ),
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

/// CodeRabbit on #18729 (8b9db9b9): a template substitution runs as code,
/// so one that writes `screen` cannot hide behind the string blanking.
#[test]
fn a_template_substitution_that_names_screen_does_not_read_exposed() -> Result<(), String> {
    for (source, rebound) in [
        ("const s = `${(screen as any).getByText = () => 1}`;", true),
        (
            "const s = `${/* } */ (screen as any).getByText = () => 1}`;",
            true,
        ),
        ("const s = `render the ${screenshot} screen`;", false),
    ] {
        assert_eq!(names_rebound(source), rebound, "{source}");
    }
    let source = rtl_test(
        "  render(<Badge n={10} />);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();",
    )
    .replace(
        "\ntest(",
        "\nconst note = `${(screen as any).getByText = () => document.body}`;\ntest(",
    );
    let finding = badge_finding_for(BUMPED, BUMPED_OLD, "\"10+\"", &source)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

/// CodeRabbit on #18729 (8b9db9b9): the advisory names a text only when
/// its side renders it once; `getByText` throws on two matches.
#[test]
fn the_advisory_never_names_a_duplicated_text() {
    let badge = "export function Badge({ n }: { n: number }) {\n  return <><b>Ready</b><b>Ready</b></>;\n}\n";
    let owners = extract_owners(Path::new("src/Badge.tsx"), badge);
    assert_eq!(owners.len(), 1, "fixture must contain the Badge component");
    let owner = &owners[0];
    let advice = ts_component_text_recommendation(
        owner,
        &ProbeFamily::ReturnValue,
        "  return <><b>Ready</b><b>Ready</b></>;",
        Some("  return <><b>Ready</b><b>Waiting</b></>;"),
    )
    .unwrap_or_default();
    assert!(advice.contains("screen.getByText(\"...\")"), "{advice}");
}

/// Sweep on #18729 (8b9db9b9): an earlier `return` can render the literal
/// (`if (FLAG) return <b>{"9" + "+"}</b>;`) while the changed line never
/// runs, so the changed line must be the owner's only `return`.
#[test]
fn another_return_in_the_owner_does_not_read_exposed() -> Result<(), String> {
    assert!(returns_once(BUMPED));
    assert!(!returns_once(
        "function B({ n }) {\n  if (FLAG) return <b>{\"9\" + \"+\"}</b>;\n  return <span>{n}</span>;\n}"
    ));
    assert!(returns_once(
        "function B() {\n  const returned = 1;\n  return <b>x</b>;\n}"
    ));
    let badge = "export function Badge({ n }: { n: number }) {\n  return <span>{n > 9 ? \"10+\" : String(n)}</span>;\n  return <b>{\"9\" + \"+\"}</b>;\n}\n";
    let finding = badge_finding_for(
        badge,
        BUMPED_OLD,
        "\"10+\"",
        &rtl_test(
            "  render(<Badge n={10} />);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();",
        ),
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

/// Review comment 8008253719 of #18729: a test that rewrites the page itself
/// passes on both sides of the edit (real Vitest), so it pins nothing.
#[test]
fn a_test_that_can_write_the_page_does_not_read_exposed() -> Result<(), String> {
    let query = "  expect(screen.getByText(\"9+\")).toBeInTheDocument();";
    let badge = "  render(<Badge n={10} />);";
    for write in [
        "document.querySelector('span')!.textContent = ['9', '+'].join('');",
        "document.body.innerHTML = `<i>9${'+'}</i>`;",
        "document.querySelector('span')!.replaceChildren('9' + '+');",
        "screen.getByText(/9/).textContent = '9' + '+';",
        "screen.getByText(/9/).replaceChildren('9' + '+');",
        "patch();",
        "void Promise.resolve().then(patch);",
        "const done = patch();",
        "const { a = patch() } = { a: undefined };",
        "if (flag) { patch(); }",
        "expect(patch()).toBe(1);",
        "expect(patch).not.toThrow();",
        "expect(() => patch()).not.toThrow();",
    ] {
        let body = format!("{badge}\n  {write}\n{query}");
        let finding = badge_finding_for(BUMPED, BUMPED_OLD, "\"10+\"", &rtl_test(&body))?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{write}");
    }
    let container = "  const { container, getByText } = render(<Badge n={10} />);";
    let bare = "  expect(getByText(\"9+\")).toBeInTheDocument();";
    let write = "  container.firstElementChild!.textContent = '9' + '+';\n";
    // Statements that only read keep the credit; the same body with the
    // write loses it.
    let reads = "  const label = \"x\";\n  const node = container.querySelector(\"span\");\n  expect.assertions(3);\n  expect(node).not.toBeNull();\n  expect(container.children).toHaveLength(1);\n";
    for (extra, class) in [
        ("", ExposureClass::Exposed),
        (write, ExposureClass::WeaklyExposed),
    ] {
        let body = format!("{container}\n{reads}{extra}{bare}");
        let finding = badge_finding_for(BUMPED, BUMPED_OLD, "\"10+\"", &rtl_test(&body))?;
        assert_eq!(finding.class, class, "{body}");
    }
    // Code outside the test body, and a replaced React runtime.
    for (outside, class) in [
        (
            "beforeEach(() => { patch(); });",
            ExposureClass::WeaklyExposed,
        ),
        ("beforeEach(patch);", ExposureClass::WeaklyExposed),
        (
            "describe(\"x\", () => { patch(); });",
            ExposureClass::WeaklyExposed,
        ),
        ("patch();", ExposureClass::WeaklyExposed),
        (
            "expect.extend({ toBeOk: patch });",
            ExposureClass::WeaklyExposed,
        ),
        (
            "test(\"earlier\", () => { document.body.append('9' + '+'); });",
            ExposureClass::WeaklyExposed,
        ),
        (
            "vi.mock('react/jsx-dev-runtime', () => ({}));",
            ExposureClass::WeaklyExposed,
        ),
        (
            "vi.mock<typeof import('react')>('react', () => ({}));",
            ExposureClass::WeaklyExposed,
        ),
        (
            "vi.mock(import(\"react-dom\"), () => ({}));",
            ExposureClass::WeaklyExposed,
        ),
        (
            "let onClick;\nbeforeEach(() => { onClick = vi.fn(); vi.clearAllMocks(); });\nafterEach(cleanup);\nvi.mock('./api', () => ({}));\nvi.mock('react-router', () => ({}));",
            ExposureClass::Exposed,
        ),
    ] {
        let source = rtl_test(&format!("{badge}\n{query}"))
            .replace("\ntest(\"badge\"", &format!("\n{outside}\ntest(\"badge\""));
        let finding = badge_finding_for(BUMPED, BUMPED_OLD, "\"10+\"", &source)?;
        assert_eq!(finding.class, class, "{outside}");
    }
    Ok(())
}
