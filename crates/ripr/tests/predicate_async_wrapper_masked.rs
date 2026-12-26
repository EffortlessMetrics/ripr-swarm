//! Public-API controls for a predicate assertion that reads only the shape
//! of an async wrapper around the changed function's output (#20329).
//!
//! The owner is `pub async fn over(qty: u32) -> bool { qty >= 10 }`, changed
//! from `qty > 10`. Each case is the whole body of the one `#[tokio::test]`
//! in the crate and calls `over(10)`, the input the two versions disagree
//! on. `tokio::spawn(over(10)).await` is a `Result` around the output,
//! `join_all([over(10)]).await` a `Vec` of outputs, `stream::once(over(10))`
//! a stream of one item and `over(10).now_or_never()` an `Option`. A body
//! that reads only whether the wrapper is `Ok`, how many items it holds or
//! whether the task finished passes for either version, so the predicate
//! finding must not read `exposed`. A body that takes the output out or
//! compares the wrapper whole keeps `exposed`.
//!
//! The crate is analyzed, never built, so it declares no dependency.
//! Static evidence only: no case here claims a runtime mutation outcome.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-predicate-async-wrapper-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // The guard owns only a directory this call created, and owns it
        // before anything is written inside.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        std::fs::create_dir(scratch.0.join("src")).map_err(|error| error.to_string())?;
        Ok(scratch)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn predicate_finding(body: &str) -> Result<Value, String> {
    let scratch = Scratch::create()?;
    let manifest =
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
    let lib = format!(
        "pub async fn over(qty: u32) -> bool {{\n    qty >= 10\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[tokio::test]\n    async fn t() {{\n        {body}\n    }}\n}}\n"
    );
    std::fs::write(scratch.0.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,1 +2,1 @@\n-    qty > 10\n+    qty >= 10\n";
    let diff_file = scratch.0.join("change.diff");
    std::fs::write(&diff_file, diff).map_err(|error| error.to_string())?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(diff_file),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .find(|finding| finding["probe"]["family"] == "predicate")
        .cloned()
        .ok_or_else(|| format!("no predicate finding: {json}"))
}

/// Bodies that pass for either version of `over`: each was run with
/// `cargo test` against both versions when the issue was filed.
const SHAPE_ONLY: &[&str] = &[
    "assert_eq!(tokio::spawn(over(10)).await.is_ok(), true);",
    "let h = tokio::spawn(over(10)); tokio::task::yield_now().await; assert_eq!(h.is_finished(), true);",
    "let h = tokio::spawn(over(10)); let id = h.id(); assert_eq!(h.id(), id); let _ = h.await;",
    "assert_eq!(format!(\"{:?}\", tokio::spawn(over(10)).await.is_ok()), \"true\");",
    "assert_eq!(futures::future::join_all([over(10)]).await.len(), 1);",
    "assert_eq!(futures::stream::iter([over(10).await]).count().await, 1);",
    "assert_eq!(futures::stream::once(over(10)).count().await, 1);",
    "assert_eq!(futures::stream::once(over(10)).collect::<Vec<_>>().await.len(), 1);",
    "assert_eq!(over(10).now_or_never().is_some(), true);",
    "let mut task = tokio_test::task::spawn(over(10)); let _ = task.poll(); assert_eq!(task.is_woken(), false);",
];

/// Bodies that fail for the old version of `over`.
const OBSERVING: &[&str] = &[
    "assert_eq!(over(10).await, true);",
    "assert_eq!(tokio::spawn(over(10)).await.unwrap(), true);",
    "assert_eq!(futures::future::join_all([over(10)]).await, [true]);",
    "assert_eq!(futures::stream::once(over(10)).collect::<Vec<_>>().await, vec![true]);",
    "assert_eq!(over(10).now_or_never(), Some(true));",
    "let mut task = tokio_test::task::spawn(over(10)); assert_eq!(task.poll(), std::task::Poll::Ready(true));",
    "assert_eq!(futures::executor::block_on(over(10)), true);",
];

#[test]
fn a_shape_only_read_of_an_async_wrapper_is_not_exposed() -> Result<(), String> {
    for body in SHAPE_ONLY {
        let finding = predicate_finding(body)?;
        assert_eq!(
            finding["classification"], "weakly_exposed",
            "{body}: {finding}"
        );
        assert_eq!(finding["ripr"]["discriminate"]["state"], "weak", "{body}");
    }
    Ok(())
}

#[test]
fn an_async_wrapper_output_taken_out_or_compared_whole_stays_exposed() -> Result<(), String> {
    // History-sync join (#17712): the imported identity gate has no route
    // through these wrappers. Main reads every row exposed.
    let mut under_credited = Vec::new();
    for body in OBSERVING {
        let finding = predicate_finding(body)?;
        if let Some(class @ ("weakly_exposed" | "static_unknown")) =
            finding["classification"].as_str()
        {
            under_credited.push(format!("{class}: {body}"));
            continue;
        }
        assert_eq!(finding["classification"], "exposed", "{body}: {finding}");
    }
    assert_eq!(
        under_credited,
        [
            "weakly_exposed: assert_eq!(tokio::spawn(over(10)).await.unwrap(), true);",
            "weakly_exposed: assert_eq!(futures::future::join_all([over(10)]).await, [true]);",
            "weakly_exposed: assert_eq!(futures::stream::once(over(10)).collect::<Vec<_>>().await, vec![true]);",
            "weakly_exposed: let mut task = tokio_test::task::spawn(over(10)); assert_eq!(task.poll(), std::task::Poll::Ready(true));",
            "static_unknown: assert_eq!(futures::executor::block_on(over(10)), true);"
        ]
    );
    Ok(())
}
