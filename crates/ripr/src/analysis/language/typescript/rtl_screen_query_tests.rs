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
        vec!["9+".to_string()]
    );
    assert_eq!(
        rendered_texts("  return <b>Sold out</b>;"),
        vec!["Sold out".to_string()]
    );
    assert!(rendered_texts("  return <b>{`${n}+`}</b>;").is_empty());
    // Two copies on the old line, one on the new: still rendered after the
    // edit, so the count change alone is not a removal.
    assert_eq!(
        rendered_texts("  return <b>{n > 99 ? \"9+\" : n > 9 ? \"9+\" : String(n)}</b>;").len(),
        2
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
    classify_change_with_alias_state(
        Path::new("src/Badge.tsx"),
        2,
        line_text,
        Some(old_line),
        &owners,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        None,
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
