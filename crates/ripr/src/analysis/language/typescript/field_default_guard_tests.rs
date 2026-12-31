//! A changed default of a destructured field, against tests that pass the
//! field and tests that leave it out (#23496).

use super::*;

fn verdict(owner: &str, changed: usize, old: &str, call: &str) -> Result<Finding, String> {
    verdict_of(owner, changed, old, call, "\"sm-a\"")
}

pub(super) fn verdict_of(
    owner: &str,
    changed: usize,
    old: &str,
    call: &str,
    expected: &str,
) -> Result<Finding, String> {
    let owner_source = format!("{owner}\n");
    let test_source = format!(
        "import {{ f }} from \"./owner\";\ntest(\"t\", () => {{ expect(f({call})).toBe({expected}); }});\n"
    );
    let new = owner
        .lines()
        .nth(changed - 1)
        .ok_or_else(|| "the changed line exists".to_string())?;
    classify_change_with_alias_state(
        Path::new("owner.ts"),
        changed,
        new,
        Some(old),
        &extract_owners(Path::new("owner.ts"), &owner_source),
        &extract_tests(Path::new("owner.test.ts"), &test_source),
        None,
        &ReExportIndex::empty(),
        None,
        None,
    )
    .ok_or_else(|| format!("a finding for {owner}"))
}

const PARAMETER: &str = "export function f({\n  size = 'lg',\n  label,\n}: { size?: string; label: string }) {\n  return size + '-' + label;\n}";

#[test]
fn a_test_that_passes_the_field_does_not_notice_its_default() -> Result<(), String> {
    let field = "  size = 'md',";
    let given = "{ size: 'sm', label: 'a' }";
    for (owner, changed, old, call) in [
        (PARAMETER, 2, field, given),
        (PARAMETER, 2, field, "{ label: 'a', 'size': 'sm' }"),
        (
            "export function f({\n  size: sz = 'lg',\n  label,\n}: any) {\n  return sz + '-' + label;\n}",
            2,
            "  size: sz = 'md',",
            given,
        ),
        (
            "export function f(label: string, {\n  size = 'lg',\n}: any = {}) {\n  return size + '-' + label;\n}",
            2,
            field,
            "'a', { size: 'sm' }",
        ),
        (
            "export const f = ({ size = 'lg', label }: any) => size + '-' + label;",
            1,
            "export const f = ({ size = 'md', label }: any) => size + '-' + label;",
            given,
        ),
        (
            "export function f(options: any) {\n  const {\n    size = 'lg',\n    label,\n  } = options;\n  return size + '-' + label;\n}",
            3,
            "    size = 'md',",
            given,
        ),
    ] {
        let finding = verdict(owner, changed, old, call)?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{owner}\n{call}"
        );
        assert!(
            finding
                .missing
                .iter()
                .any(|text| text.contains("Add a call that omits `size`")),
            "{owner}\n{:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn a_call_that_may_leave_the_field_out_keeps_its_credit() -> Result<(), String> {
    for call in [
        "{ label: 'a' }",
        "{ size: undefined, label: 'a' }",
        "{ label: 'size' }",
        "{ size: pick(), label: 'a' }",
        "{ size, label: 'a' }",
        "{ size: 'sm', ...rest, label: 'a' }",
        "{ size: 'sm', ['size']: undefined, label: 'a' }",
        "options",
    ] {
        let finding = verdict(PARAMETER, 2, "  size = 'md',", call)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{call}");
    }
    // The field that changed is `label`, which the call leaves out.
    let other = PARAMETER.replace("  label,", "  label = 'b',");
    let finding = verdict(&other, 3, "  label = 'a',", "{ size: 'sm' }")?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    // The body writes the parameter before it reads the field.
    let written = "export function f(options: any) {\n  options = strip(options);\n  const {\n    size = 'lg',\n    label,\n  } = options;\n  return size + '-' + label;\n}";
    let finding = verdict(written, 4, "    size = 'md',", "{ size: 'sm', label: 'a' }")?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn only_an_edit_of_one_default_is_read() {
    let changed = |old: &str, new: &str| {
        let source = PARAMETER.replace("  size = 'lg',", new);
        field_default_guard::changed_field_default(Path::new("owner.ts"), &source, 1, new, old)
            .map(|change| change.field)
    };
    assert_eq!(
        changed("  size = 'md',", "  size = 'lg',").as_deref(),
        Some("size")
    );
    assert_eq!(
        changed("  size = 'md', a = 1,", "  size = 'lg', a = 2,"),
        None
    );
    assert_eq!(changed("  width = 'md',", "  size = 'lg',"), None);
    assert_eq!(changed("  size,", "  size = 'lg',"), None);
}
