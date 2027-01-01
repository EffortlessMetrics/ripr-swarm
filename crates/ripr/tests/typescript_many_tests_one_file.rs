//! #20787: one TypeScript test file holding many tests of the changed
//! function is analyzed in near-linear time. Each related test used to blank
//! every sibling test body out of the whole file again, so 1 000 one-line
//! tests took about two minutes in a debug build (tests x tests x file size).

#![cfg(feature = "lang-typescript")]

use ripr::app::check_workspace_with_config;
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use ripr::{CheckInput, ExposureClass};
use std::path::PathBuf;
use std::time::{Duration, Instant};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const TESTS: usize = 1000;
/// The fixed tree finishes in about 3 s in a debug build; the old reading
/// took about 115 s.
const BUDGET: Duration = Duration::from_secs(60);

#[test]
fn many_tests_of_the_changed_function_in_one_file_stay_fast() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-ts-many-tests-{}", std::process::id()));
    let scratch = Scratch(root.clone());
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
    let mut test_file = String::from("import { f0 } from \"../src/m\";\n");
    for index in 0..TESTS {
        test_file.push_str(&format!(
            "test(\"t{index}\", () => {{ expect(f0({index})).toBe({index}); }});\n"
        ));
    }
    let source = "export function f0(x: number): number {\n    if (x >= 3) { return x; }\n    return 0;\n}\n";
    let diff = "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,4 +1,4 @@\n export function f0(x: number): number {\n-    if (x > 3) { return x; }\n+    if (x >= 3) { return x; }\n     return 0;\n }\n";
    for (path, contents) in [
        ("ripr.toml", "[languages]\nenabled = ['typescript']\n"),
        (
            "package.json",
            "{\"name\":\"p\",\"devDependencies\":{\"jest\":\"1\"}}",
        ),
        ("src/m.ts", source),
        ("tests/m.test.ts", test_file.as_str()),
        ("change.diff", diff),
    ] {
        std::fs::write(root.join(path), contents).map_err(|error| error.to_string())?;
    }
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::TypeScript];
    let started = Instant::now();
    let report = check_workspace_with_config(
        CheckInput {
            root: root.clone(),
            diff_file: Some(root.join("change.diff")),
            ..CheckInput::default()
        },
        &config,
    )?;
    let elapsed = started.elapsed();
    let classes: Vec<ExposureClass> = report
        .findings
        .iter()
        .map(|finding| finding.class.clone())
        .collect();
    // Test `t3` asserts `f0(3) === 3`; with `x > 3` it was 0. The one-line
    // guard reads like the same guard over three lines (#23388).
    assert_eq!(classes, vec![ExposureClass::Exposed]);
    assert!(
        elapsed < BUDGET,
        "{TESTS} tests of one function took {elapsed:?}, budget {BUDGET:?}"
    );
    drop(scratch);
    Ok(())
}
