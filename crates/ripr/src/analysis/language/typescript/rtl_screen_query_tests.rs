//! #17571: Testing Library screen-query pins.

use super::*;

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
    assert_eq!(rendered_texts("  return <b />;"), Some(Vec::new()));
    // Two copies on the old line, one on the new: still rendered after the
    // edit, so the count change alone is not a removal.
    assert_eq!(
        rendered_texts("  return <b>{n > 99 ? \"9+\" : n > 9 ? \"9+\" : String(n)}</b>;")
            .map(|texts| texts.len()),
        Some(2)
    );
}

#[test]
fn rendered_texts_of_an_unreadable_line_are_unknown() {
    for unreadable in [
        "  return <b>{`${n}+`}</b>;",
        "  return <b>{\"9\\+\"}</b>;",
        "  return <p>Don't stop</p>;",
        "  return <p>Don't stop, it's {n}</p>;",
    ] {
        assert_eq!(rendered_texts(unreadable), None, "{unreadable}");
    }
}

#[test]
fn unreadable_new_line_does_not_read_exposed() -> Result<(), String> {
    // Graphite 4871516171: the new line keeps `"9+"` beside a template
    // substitution. Read as "renders nothing" it looked like a removal of
    // `"9+"`, yet `n={10}` renders `9+` on both sides of the edit.
    let badge = "export function Badge({ n }: { n: number }) {\n  return <span>{n > 9 ? \"9+\" : `${n}`}</span>;\n}\n";
    let old_line = "  return <span>{n > 9 ? \"9+\" : \"small\"}</span>;";
    let body =
        "  render(<Badge n={10} />);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();";
    let finding = badge_finding_for(badge, old_line, "`${n}`", &rtl_test(body))?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn attribute_value_detection_reads_any_attribute_quote() {
    for source in [
        "<button aria-label=\"Save\">Submit</button>",
        "<button title='Save'>Submit</button>",
        "<button aria-label={\"Save\"}>Submit</button>",
        "<img alt = { `Save` } />",
    ] {
        assert!(attribute_value_names(source, "Save"), "{source}");
    }
    for source in [
        "<button>Save</button>",
        "<button aria-label=\"Save draft\">Save</button>",
        "{n === \"Save\" ? \"a\" : \"b\"}",
    ] {
        assert!(!attribute_value_names(source, "Save"), "{source}");
    }
}

#[test]
fn role_name_supplied_by_an_attribute_does_not_read_exposed() -> Result<(), String> {
    // Review 6278785043 finding 1: `aria-label` names the button on both
    // sides; real vitest passes on old, new and a mutant emptying `Submit`.
    let body = "  render(<Badge n={10} />);\n  expect(screen.getByRole(\"button\", { name: \"Save\" })).toBeInTheDocument();";
    for (badge, old_line, marker) in [
        (
            "export function Badge({ n }: { n: number }) {\n  return <button aria-label=\"Save\">Submit</button>;\n}\n",
            "  return <button>Save</button>;",
            "Submit",
        ),
        (
            "export function Badge({ n }: { n: number }) {\n  return <button>Save</button>;\n}\n",
            "  return <button aria-label=\"Save\">Submit</button>;",
            ">Save<",
        ),
    ] {
        let finding = badge_finding_for(badge, old_line, marker, &rtl_test(body))?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{badge}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn render_tree_must_hold_the_owner_alone() {
    for accepted in [
        "  render(<Badge n={10} />);",
        "  const { getByText } = render(<Badge n={10} />);",
        "  render(<div><Badge n={10} /></div>);",
        "  render(<><main><Badge n={10} /></main></>);",
    ] {
        assert!(renders_owner_alone(accepted, "Badge"), "{accepted}");
    }
    for refused in [
        "  render(<div><Badge n={3} /><Legend /></div>);",
        "  render(<div>9+<Badge n={3} /></div>);",
        "  render(<Panel><Badge n={3} /></Panel>);",
        "  render(<div className=\"x\"><Badge n={3} /></div>);",
        "  render(<Badge n={3} extra={<Legend />} />);",
        "  render(<Badge n={3}>9+</Badge>);",
        "  render(<Badge n={3} />, { wrapper: Legend });",
        "  render(<Badge n={10} />);\n  rerender(<Legend />);",
        "  renderBadge(10);",
    ] {
        assert!(!renders_owner_alone(refused, "Badge"), "{refused}");
    }
}

#[test]
fn text_rendered_by_a_sibling_component_does_not_read_exposed() -> Result<(), String> {
    // Review 6278785043 finding 2: `Legend` renders "9+" on both sides and
    // `n={3}` never takes the changed arm; real vitest passes on old, new and
    // a mutant emptying the "10+" arm.
    let test_source = "import { render, screen } from \"@testing-library/react\";\nimport { expect, test } from \"vitest\";\nimport { Badge } from \"./Badge\";\nimport { Legend } from \"./Legend\";\n\ntest(\"badge\", () => {\n  render(<div><Badge n={3} /><Legend /></div>);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();\n});\n";
    let finding = badge_finding(test_source)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    // Discriminating control: the owner wrapped in a bare DOM tag keeps credit.
    let wrapped = badge_finding(&rtl_test(
        "  render(<div><Badge n={10} /></div>);\n  expect(screen.getByText(\"9+\")).toBeInTheDocument();",
    ))?;
    assert_eq!(wrapped.class, ExposureClass::Exposed, "{wrapped:?}");
    Ok(())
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
    // Run the adapter's diff path on a scratch workspace, as `ripr check`
    // does: it resolves `./Badge` on disk and reads the probe shape from the
    // removed and added lines.
    use crate::analysis::language::typescript::{
        ChangedFile, LanguageAdapter, OraclePolicy, TypeScriptAdapter,
        tests::{ts_analysis_options, ts_unique_tempdir, ts_write_file},
    };
    let root = ts_unique_tempdir("rtl-screen-query")?;
    ts_write_file(&root.join("src/Badge.tsx"), badge)?;
    ts_write_file(&root.join("src/Badge.test.tsx"), test_source)?;
    let changed = ChangedFile {
        path: PathBuf::from("src/Badge.tsx"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            text: line_text.to_string(),
            new_side_line: 2,
        }],
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            text: old_line.to_string(),
            new_side_line: 2,
        }],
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
        .find(|finding| finding.probe.location.line == 2)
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
        assert_ne!(finding.class, ExposureClass::Exposed, "{body}: {finding:?}");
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
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn unawaited_find_by_text_does_not_read_exposed() -> Result<(), String> {
    let body = "  render(<Badge n={10} />);\n  expect(screen.findByText(\"9+\")).toBeTruthy();";
    let finding = badge_finding(&rtl_test(body))?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}
