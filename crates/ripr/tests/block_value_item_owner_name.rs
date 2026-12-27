//! End-to-end witness for two #14087 residuals of the bare-call binding.
//!
//! * A `const`, `static` or tuple `struct` of the owner's name declared in a
//!   nested block of the test body binds every bare call inside that block.
//!   When every bare call sits in such a block, the test never runs the
//!   changed `fn render`, so it gets no `exposed` reading from those calls,
//!   matching the same `const` at the top of the test body.
//! * A call spelled `r#render(..)` is a call of `render`: beside a rival
//!   `render` it settles like the plain spelling and lends the owner no
//!   reach.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OWNERS: &str = "pub fn render(x: i32) -> i32 { if x > 99 { 10 } else { 0 } }
pub fn other(x: i32) -> i32 { if x > 99 { 10 } else { 0 } }
";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,1 +1,1 @@
-pub fn render(x: i32) -> i32 { if x >= 100 { 10 } else { 0 } }
+pub fn render(x: i32) -> i32 { if x > 99 { 10 } else { 0 } }
";

const CALLS: &str = "assert_eq!(render(100), 10); assert_eq!(render(99), 0);";

const ITEM: &str = "#[allow(non_upper_case_globals)] const render: fn(i32) -> i32 = other;";

/// The class of the one finding on line 1 for a `tests` module (with
/// `use super::*;`) holding a test whose body is `body`.
fn class_of(body: &str) -> Result<ExposureClass, String> {
    class_in(
        &format!(
            "{OWNERS}
#[cfg(test)]
mod tests {{
    use super::*;
    #[test]
    fn t() {{
        {body}
    }}
}}
"
        ),
        DIFF,
    )
}

/// The class of the one finding on line 1 of `lib` under `diff`.
fn class_in(lib: &str, diff: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root: PathBuf = std::env::temp_dir().join(format!(
        "ripr-block-value-item-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    let written = (|| -> Result<ExposureClass, String> {
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"block-value-item\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(root.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
        std::fs::write(root.join("diff.patch"), diff).map_err(|error| error.to_string())?;
        let output = check_workspace(CheckInput {
            root: root.clone(),
            base: None,
            diff_file: Some(root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let finding = output
            .findings
            .iter()
            .find(|finding| finding.probe.location.line == 1)
            .ok_or_else(|| format!("premise: a finding on line 1 of {lib}"))?;
        Ok(finding.class.clone())
    })();
    let _ = std::fs::remove_dir_all(&root);
    written
}

#[test]
fn plain_calls_of_the_owner_are_exposed() -> Result<(), String> {
    // Premise: the boundary pair reads `exposed` when the calls reach the owner.
    assert_eq!(class_of(CALLS)?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_value_item_in_a_nested_block_reads_like_one_at_the_top_of_the_body() -> Result<(), String> {
    let top = class_of(&format!("{ITEM} {CALLS}"))?;
    assert_ne!(
        top,
        ExposureClass::Exposed,
        "premise: the top-level item withholds"
    );
    let static_item = "#[allow(non_upper_case_globals)] static render: fn(i32) -> i32 = other;";
    for body in [
        format!("{{ {ITEM} {CALLS} }}"),
        format!("{{ {static_item} {{ {CALLS} }} }}"),
        format!("let _ = 1; {{ {ITEM} {CALLS} }}"),
    ] {
        assert_eq!(class_of(&body)?, top, "{body}");
    }
    Ok(())
}

#[test]
fn a_call_outside_the_items_block_still_reaches_the_owner() -> Result<(), String> {
    for body in [
        // The boundary call runs the owner before the block.
        format!("assert_eq!(render(100), 10); {{ {ITEM} assert_eq!(render(99), 0); }}"),
        // An inner block imports the owner again.
        format!("{{ {ITEM} {{ use super::render; {CALLS} }} }}"),
        // The qualified calls name the owner.
        format!(
            "{{ {ITEM} assert_eq!(super::render(100), 10); assert_eq!(super::render(99), 0); }}"
        ),
    ] {
        // #19523: a pin in the item's block may run the block's `render`, so
        // only the qualified calls keep the pair (#19595 tracks the re-import).
        let exposed = body.contains("super::render(");
        assert_eq!(
            class_of(&body)? == ExposureClass::Exposed,
            exposed,
            "{body}"
        );
    }
    Ok(())
}

const RIVAL_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,1 +1,1 @@
-pub mod a { pub fn render(x: i32) -> i32 { if x >= 100 { 10 } else { 0 } } }
+pub mod a { pub fn render(x: i32) -> i32 { if x > 99 { 10 } else { 0 } } }
";

/// `a::render` changed; the test globs `b`, so its bare calls run `b::render`.
fn rival_class(call: &str) -> Result<ExposureClass, String> {
    class_in(
        &format!(
            "pub mod a {{ pub fn render(x: i32) -> i32 {{ if x > 99 {{ 10 }} else {{ 0 }} }} }}
pub mod b {{ pub fn render(x: i32) -> i32 {{ if x > 99 {{ 10 }} else {{ 0 }} }} }}
#[cfg(test)]
mod tests {{
    use crate::b::*;
    #[test]
    fn t() {{
        assert_eq!({call}(100), 10);
        assert_eq!({call}(99), 0);
    }}
}}
"
        ),
        RIVAL_DIFF,
    )
}

#[test]
fn a_raw_identifier_call_settles_like_the_plain_spelling() -> Result<(), String> {
    let plain = rival_class("render")?;
    assert_ne!(
        plain,
        ExposureClass::Exposed,
        "premise: the glob binds b::render"
    );
    assert_eq!(rival_class("r#render")?, plain);
    // The owner spelled through a raw path segment is still the owner, and
    // swarm main reads both `exposed`. #17712: on the public history join the
    // #12010 identity gate binds a path-qualified call through the owner
    // return pin, which refuses a raw segment, so the raw spelling stays at
    // the lower `weakly_exposed`.
    assert_eq!(rival_class("crate::a::render")?, ExposureClass::Exposed);
    assert_eq!(
        rival_class("crate::r#a::r#render")?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}
