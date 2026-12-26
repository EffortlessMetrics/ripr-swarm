//! A changed fallback must reach the result of the same call that omits it
//! (#5573, including the more-itertools nth example).

use super::super::super::owners_tests::{extract_owners, extract_tests};
use super::super::{PythonNoBehaviorContext, classify_change_with_context};
use crate::domain::{ExposureClass, StaticLimitKind};
use std::path::Path;

const PICK: &str =
    "def pick(items, i, default=0):\n    return items[i] if i < len(items) else default\n";
const NTH: &str = "from itertools import islice\n\ndef nth(iterable, n, default=0):\n    \"\"\"Returns the nth item or a default value.\"\"\"\n    return next(islice(iterable, n, None), default)\n";

fn classify(source: &str, imports: &str, body: &str) -> Result<ExposureClass, String> {
    let (index, header) = source
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("default=0"))
        .ok_or_else(|| "missing defaulted parameter".to_owned())?;
    let path = Path::new("pick.py");
    let tests = format!("{imports}\n\ndef test_lookup():\n    {body}\n");
    let finding = classify_change_with_context(
        path,
        index + 1,
        header,
        Some(&header.replace("default=0", "default=None")),
        &extract_owners(path, source),
        &extract_tests(Path::new("test_pick.py"), &tests),
        PythonNoBehaviorContext {
            sole_line_replacement: true,
            ..PythonNoBehaviorContext::default()
        },
        Some(source),
    )
    .ok_or_else(|| "default change should classify".to_owned())?;
    if finding.class == ExposureClass::StaticUnknown {
        assert_eq!(
            finding.static_limit_kind,
            Some(StaticLimitKind::UnsupportedSyntax)
        );
        assert!(finding.activation.missing_discriminators.is_empty());
    }
    Ok(finding.class)
}

#[test]
fn omitted_in_range_and_explicit_out_of_range_do_not_combine() -> Result<(), String> {
    let basic = "assert pick([1, 2], 0) == 1";
    let explicit = "assert pick([1], 5, 'z') == 'z'";
    for body in [
        format!("{basic}\n\ndef test_override():\n    {explicit}"),
        format!("{explicit}\n\ndef test_basic():\n    {basic}"),
        format!("pick([1], 1)\n    {basic}"),
        "assert pick([1, 2], 1) == 2".to_owned(),
        "values = list(range(1))\n    assert pick(values, 0) == 0".to_owned(),
    ] {
        assert_eq!(
            classify(PICK, "from pick import pick", &body)?,
            ExposureClass::StaticUnknown,
            "{body}"
        );
    }
    assert_eq!(
        classify(PICK, "from pick import pick", explicit)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn omitted_out_of_range_or_unconditional_return_keeps_credit() -> Result<(), String> {
    for body in [
        "assert pick([1], 1) == 0",
        "assert pick([], 0) == 0",
        "assert pick(i=1, items=[1]) == 0",
        "assert pick([1], 1) == 0\n\ndef test_other():\n    assert pick([1, 2], 0) == 1",
    ] {
        assert_eq!(
            classify(PICK, "from pick import pick", body)?,
            ExposureClass::Exposed,
            "{body}"
        );
    }
    let source = "def pick(items, i, default=0):\n    return default\n";
    assert_eq!(
        classify(source, "from pick import pick", "assert pick([1], 0) == 0")?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn next_islice_requires_the_omitting_call_to_be_exhausted() -> Result<(), String> {
    let mixed =
        "assert nth([1], 0) == 1\n\ndef test_override():\n    assert nth([1], 5, 'z') == 'z'";
    assert_eq!(
        classify(NTH, "from pick import nth", mixed)?,
        ExposureClass::StaticUnknown
    );
    assert_eq!(
        classify(NTH, "import pick as seq", "assert seq.nth([1], 1) == 0")?,
        ExposureClass::Exposed
    );
    let rebound = NTH.replace("\ndef nth", "\nislice = replacement\ndef nth");
    assert_eq!(
        classify(&rebound, "from pick import nth", "assert nth([1], 1) == 0")?,
        ExposureClass::StaticUnknown
    );
    Ok(())
}
