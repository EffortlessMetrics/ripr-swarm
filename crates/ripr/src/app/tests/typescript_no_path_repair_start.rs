//! End-to-end pins for the `no repair start offered` line under a TypeScript
//! `no_static_path` finding (#18347). Each case runs the production `check`
//! path on an on-disk workspace, so the Next step comes from the real
//! producer: the line may say "inspect existing test calls as the Next step
//! above says" only when that Next step asks for it.

use crate::app::navigation::{CheckRepairRoute, RepairRouteRefusal};
use crate::domain::{ExposureClass, OwnerKind, TYPESCRIPT_INSPECT_CALLS_STEP};
use std::fs;

const CONFIG: &str = "[languages]\nenabled = [\"rust\", \"typescript\"]\n";
const PACKAGE_JSON: &str =
    "{\n  \"name\": \"cart\",\n  \"devDependencies\": { \"vitest\": \"^1.0.0\" }\n}\n";
const UNRELATED_TEST: &str = "import { expect, test } from \"vitest\";\n\ntest(\"adds\", () => {\n  expect(1 + 1).toBe(2);\n});\n";

struct Checked {
    owner_kind: Option<OwnerKind>,
    next_step: String,
    inspect_first: bool,
    line: String,
}

/// Checks a change of line `at` (1-based) of `source` from `before`, and
/// reads the repair-start refusal of its one finding.
fn check(label: &str, source: &str, at: usize, before: &str) -> Result<Checked, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("system time: {error}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-typescript-no-path-{label}-{}-{stamp}",
        std::process::id()
    ));
    let after = source
        .lines()
        .nth(at - 1)
        .ok_or_else(|| format!("{label}: no line {at}"))?;
    let diff = format!(
        "diff --git a/src/cart.ts b/src/cart.ts\n--- a/src/cart.ts\n+++ b/src/cart.ts\n@@ -{at},1 +{at},1 @@\n-{before}\n+{after}\n"
    );
    let checked = (|| -> Result<Checked, String> {
        for (path, contents) in [
            ("package.json", PACKAGE_JSON),
            ("ripr.toml", CONFIG),
            ("src/cart.ts", source),
            ("tests/other.test.ts", UNRELATED_TEST),
            ("diff.patch", diff.as_str()),
        ] {
            let path = root.join(path);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|error| format!("create {}: {error}", parent.display()))?;
            }
            fs::write(&path, contents)
                .map_err(|error| format!("write {}: {error}", path.display()))?;
        }
        let config = crate::config::tests_only_parse(CONFIG)?;
        let output = crate::app::check_workspace_with_config(
            crate::CheckInput {
                root: root.clone(),
                base: None,
                diff_file: Some(root.join("diff.patch")),
                mode: crate::Mode::Draft,
                format: crate::OutputFormat::Human,
                include_unchanged_tests: true,
                perl_facts_path: None,
                suppression_policy: None,
                git_timeout: None,
                git_candidate: None,
                scope: Default::default(),
            },
            &config,
        )?;
        let [finding] = output.findings.as_slice() else {
            return Err(format!(
                "{label}: expected one finding, got {}",
                output.findings.len()
            ));
        };
        if finding.class != ExposureClass::NoStaticPath {
            return Err(format!("{label}: unexpected class {:?}", finding.class));
        }
        let route = crate::app::task_first::check_repair_route(&root, &config, &output, &mut None);
        let CheckRepairRoute::Refused(refusal) = route else {
            return Err(format!("{label}: expected a refusal, got {route:?}"));
        };
        let RepairRouteRefusal::PreviewPacketNotComplete { inspect_first, .. } = &refusal else {
            return Err(format!("{label}: unexpected refusal {refusal:?}"));
        };
        Ok(Checked {
            owner_kind: finding.owner_kind,
            next_step: finding.recommended_next_step.clone().unwrap_or_default(),
            inspect_first: *inspect_first,
            line: refusal.advisory(""),
        })
    })();
    fs::remove_dir_all(&root)
        .map_err(|error| format!("remove fixture {}: {error}", root.display()))?;
    checked
}

#[test]
fn function_owner_line_repeats_the_inspection_step() -> Result<(), String> {
    let checked = check(
        "function",
        "export function total(price: number): number {\n  return price * 3;\n}\n",
        2,
        "  return price * 2;",
    )?;
    assert_eq!(checked.owner_kind, Some(OwnerKind::Function));
    assert!(
        checked.next_step.contains(TYPESCRIPT_INSPECT_CALLS_STEP),
        "{}",
        checked.next_step
    );
    assert!(checked.inspect_first);
    assert!(
        checked
            .line
            .contains("inspect existing test calls as the Next step above says"),
        "{}",
        checked.line
    );
    Ok(())
}

#[test]
fn owners_with_another_next_step_keep_the_general_line() -> Result<(), String> {
    for (label, source, at, before, owner_kind, step) in [
        (
            "method",
            "export class Cart {\n  total(price: number): number {\n    return price * 3;\n  }\n}\n",
            3,
            "    return price * 2;",
            OwnerKind::Method,
            "method receiver relation is missing context",
        ),
        (
            "module-value",
            "export const CART_LIMIT = 30;\n",
            1,
            "export const CART_LIMIT = 20;",
            OwnerKind::ModuleFunction,
            "module initializer observer is missing context",
        ),
    ] {
        let checked = check(label, source, at, before)?;
        assert_eq!(checked.owner_kind, Some(owner_kind), "{label}");
        assert!(
            checked.next_step.contains(step),
            "{label}: {}",
            checked.next_step
        );
        assert!(!checked.inspect_first, "{label}");
        assert!(
            !checked.line.contains("inspect existing test calls")
                && checked
                    .line
                    .contains("add or strengthen the test by hand as the Next step above says"),
            "{label}: {}",
            checked.line
        );
    }
    Ok(())
}
