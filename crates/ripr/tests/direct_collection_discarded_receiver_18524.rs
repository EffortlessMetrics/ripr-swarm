//! #18410 / #18524: an assertion on a direct collection receiver
//! (`add(&mut v, 11)`) reads a value the owner never wrote when the test
//! rebinds the name, reassigns it, or empties, overwrites or swaps out its
//! contents (`v.clear()`, `mem::take(&mut v)`, `v[0] = 11`, ...) and refills
//! it before the assertion. The push findings then stay below `exposed`. An
//! untouched receiver, or one only sorted, cloned or read between the call
//! and the assertion, keeps its credit.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, patch: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-direct-collection-discarded-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let repo = Self { root };
        repo.write(
            "Cargo.toml",
            "[package]\nname = \"pkg\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )?;
        repo.write("src/lib.rs", lib)?;
        repo.write("diff.patch", patch)?;
        Ok(repo)
    }

    fn write(&self, relative: &str, content: &str) -> Result<(), String> {
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("create {} failed: {error}", parent.display()))?;
        }
        std::fs::write(&path, content)
            .map_err(|error| format!("write {} failed: {error}", path.display()))
    }

    fn push_findings(&self) -> Result<Vec<Finding>, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        Ok(output
            .findings
            .into_iter()
            .filter(|finding| {
                matches!(
                    finding.probe.family,
                    ProbeFamily::SideEffect | ProbeFamily::CallDeletion
                )
            })
            .collect())
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn lib(middle: &str, assertion: &str) -> String {
    lib_with_helpers(middle, assertion, "")
}

/// `helpers` sit in the test module, before the test.
fn lib_with_helpers(middle: &str, assertion: &str, helpers: &str) -> String {
    format!(
        "pub fn add(v: &mut Vec<u32>, x: u32) {{\n    v.push(x * 1);\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n{helpers}\n    #[test]\n    fn records_into_the_bag() {{\n        let mut v = Vec::new();\n        add(&mut v, 11);\n{middle}        {assertion}\n    }}\n}}\n"
    )
}

const PATCH: &str = "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn add(v: &mut Vec<u32>, x: u32) {\n-    v.push(x);\n+    v.push(x * 1);\n }\n";

/// The classes of the push findings (call deletion and side effect), after
/// checking both probes exist.
fn classes(middle: &str, assertion: &str) -> Result<Vec<ExposureClass>, String> {
    classes_of(&lib(middle, assertion))
}

fn classes_of(source: &str) -> Result<Vec<ExposureClass>, String> {
    let repo = TempRepo::create(source, PATCH)?;
    let found = repo.push_findings()?;
    if found.len() != 2 {
        return Err(format!("premise: two push findings, got {found:?}"));
    }
    Ok(found.into_iter().map(|finding| finding.class).collect())
}

#[test]
fn a_rebound_or_reassigned_receiver_is_not_credited() -> Result<(), String> {
    for middle in [
        "        let v = vec![11];\n",
        "        let mut v = vec![11];\n",
        "        v = vec![11];\n",
    ] {
        for assertion in ["assert_eq!(v, vec![11]);", "assert_eq!(vec![11], v);"] {
            for class in classes(middle, assertion)? {
                if class == ExposureClass::Exposed {
                    return Err(format!("{middle}{assertion}: must not be exposed"));
                }
            }
        }
    }
    Ok(())
}

#[test]
fn a_later_escape_discard_or_parameter_shadow_is_not_credited() -> Result<(), String> {
    for (middle, assertion) in [
        (
            "        let old = std::mem::take(&mut v);\n        v.push(11);\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        std::mem::replace(&mut v, vec![11]);\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        let mut w = vec![11];\n        std::mem::swap(&mut v, &mut w);\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        let mut w = vec![11];\n        std::mem::swap(&mut w, &mut v);\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        v.clear();\n        v.extend([11]);\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        v.truncate(0);\n        v.push(11);\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        v.drain(..);\n        v.push(11);\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        v.retain(|x| *x > 100);\n        v.push(11);\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        let _tail = v.split_off(0);\n        v.push(11);\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "",
            "let f = |v: Vec<u32>| assert_eq!(v, vec![11]);\n        f(vec![11]);",
        ),
        (
            "",
            "let f = |v| assert_eq!(v, vec![11]);\n        f(vec![11]);",
        ),
        (
            "        fn chk(v: Vec<u32>) {\n            assert_eq!(v, vec![11]);\n        }\n",
            "chk(vec![11]);",
        ),
        ("        v.fill(11);\n", "assert_eq!(v, vec![11]);"),
        ("        v[0] = 11;\n", "assert_eq!(v, vec![11]);"),
        (
            "        v[0] += 0;\n        v[0] = 11;\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        v.pop();\n        v.push(11);\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        for x in v.iter_mut() {\n            *x = 11;\n        }\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        for x in &mut v {\n            *x = 11;\n        }\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        *v.last_mut().unwrap() = 11;\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        let mut reset = || v.clear();\n        reset();\n        v.push(11);\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        if true {\n            v.clear();\n        }\n        v.push(11);\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        Vec::clear(&mut v);\n        v.push(11);\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        let r = &mut v;\n        r.clear();\n        r.push(11);\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        println!(\"{}\", { v.clear(); v.push(11); 0 });\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        macro_rules! reset {\n            ($v:ident) => {\n                $v.clear();\n                $v.push(11);\n            };\n        }\n        reset!(v);\n",
            "assert_eq!(v, vec![11]);",
        ),
        ("        v.push(5);\n", "assert_eq!(v.first(), Some(&11));"),
        (
            "        let s = &mut v[..];\n        s.fill(11);\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        let r = &mut v[0];\n        *r = 11;\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        let mut w = 11;\n        std::mem::swap(&mut v[0], &mut w);\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        for x in &mut v[..] {\n            *x = 11;\n        }\n",
            "assert_eq!(v, vec![11]);",
        ),
        ("        v[..].fill(11);\n", "assert_eq!(v, vec![11]);"),
        (
            "        use std::mem::swap as exchange;\n        let mut w = vec![11];\n        exchange(&mut v, &mut w);\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        use std::mem as m;\n        let mut w = vec![11];\n        m::swap(&mut v, &mut w);\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        use std::mem::swap;\n        let mut w = vec![11];\n        swap(&mut v, &mut w);\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        let mut w = vec![11];\n        <[u32]>::swap_with_slice(&mut v, &mut w);\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        let x;\n        (v[0], x) = (11, 1);\n        let _ = x;\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        v[0..1].copy_from_slice(&[11]);\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        let ref mut r = v;\n        r.clear();\n        r.push(11);\n",
            "assert_eq!(v, vec![11]);",
        ),
        (
            "        macro_rules! wipe {\n            () => {\n                v.clear();\n                v.push(11);\n            };\n        }\n        wipe!();\n",
            "assert_eq!(v, vec![11]);",
        ),
    ] {
        for class in classes(middle, assertion)? {
            if class == ExposureClass::Exposed {
                return Err(format!("{middle}{assertion}: must not be exposed"));
            }
        }
    }
    Ok(())
}

#[test]
fn an_untouched_or_read_only_receiver_keeps_its_credit() -> Result<(), String> {
    for middle in [
        "",
        "        v.sort();\n",
        "        let w = v.clone();\n",
        "        let other = vec![1];\n",
        "        v.sort();\n        v.reverse();\n",
        "        let f = |v: Vec<u32>| v.len();\n        let _ = f(vec![1]);\n",
        "        let g = |mut v: Vec<u32>| {\n            v.clear();\n            v\n        };\n        let _ = g(vec![1]);\n",
        "        println!(\"{:?} {}\", v, v.len());\n",
        "        let n = v.len();\n        let _ = v.first().copied().unwrap_or(n as u32);\n",
        "        v.clear();\n        add(&mut v, 11);\n",
        "        fn helper(v: &mut Vec<u32>) {\n            v.clear();\n        }\n",
        "        println!(\"{} {:?}\", v[0], v);\n        dbg!(&v[0]);\n",
        "        let _ = matches!(v.first(), Some(&11)) && v.starts_with(&[11]);\n",
    ] {
        for class in classes(middle, "assert_eq!(v, vec![11]);")? {
            if class != ExposureClass::Exposed {
                return Err(format!(
                    "{middle}: the control must stay exposed: {class:?}"
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn a_writer_defined_before_the_owner_call_is_not_credited() -> Result<(), String> {
    for (before, after) in [
        (
            "        macro_rules! reset {\n            () => {\n                v.clear();\n                v.push(11);\n            };\n        }\n",
            "        reset!();\n",
        ),
        (
            "        let p = &raw mut v;\n",
            "        unsafe { (*p).clear(); (*p).push(11) };\n",
        ),
    ] {
        let source = format!(
            "pub fn add(v: &mut Vec<u32>, x: u32) {{\n    v.push(x * 1);\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn records_into_the_bag() {{\n        let mut v = Vec::new();\n{before}        add(&mut v, 11);\n{after}        assert_eq!(v, vec![11]);\n    }}\n}}\n"
        );
        let repo = TempRepo::create(&source, PATCH)?;
        let found = repo.push_findings()?;
        if found.len() != 2 {
            return Err(format!("premise: two push findings, got {found:?}"));
        }
        if found
            .iter()
            .any(|finding| finding.class == ExposureClass::Exposed)
        {
            return Err(format!("{before}{after}: must not be exposed"));
        }
    }
    Ok(())
}

/// #18565: a later `&mut v` lent to a helper that does not call the owner
/// (here one that overwrites the vector) discards the owner's write just as
/// `mem::take` does. The assertion passes even with `add` emptied.
#[test]
fn a_later_loan_to_a_non_forwarding_helper_is_not_credited() -> Result<(), String> {
    for (helpers, middle) in [
        (
            "\n    fn reset(v: &mut Vec<u32>) {\n        *v = vec![11];\n    }\n",
            "        reset(&mut v);\n",
        ),
        (
            "\n    fn refill(v: &mut Vec<u32>, x: u32) {\n        v.clear();\n        v.push(x);\n    }\n",
            "        refill(&mut v, 11);\n",
        ),
        (
            "\n    mod util {\n        pub fn reset(v: &mut Vec<u32>) {\n            *v = vec![11];\n        }\n    }\n",
            "        util::reset(&mut v);\n",
        ),
        (
            "\n    fn reset(v: &mut Vec<u32>) {\n        *v = vec![11];\n    }\n",
            "        self::reset(&mut v);\n",
        ),
        (
            "",
            "        fn reset(v: &mut Vec<u32>) {\n            *v = vec![11];\n        }\n        reset(&mut v);\n",
        ),
        // Not defined anywhere the index can see: unresolved, fail closed.
        ("", "        external_reset(&mut v);\n"),
        (
            "\n    struct Bag<'a>(&'a mut Vec<u32>);\n    impl Bag<'_> {\n        fn reset(&mut self) {\n            *self.0 = vec![11];\n        }\n    }\n",
            "        Bag(&mut v).reset();\n",
        ),
        // A type with one forwarding method beside non-forwarding ones: the
        // credit follows the function actually called (#18881 review).
        (BAG_WITH_ONE_FORWARDER, "        Bag::wipe(&mut v);\n"),
        (BAG_WITH_ONE_FORWARDER, "        Bag(&mut v).reset();\n"),
    ] {
        let source = lib_with_helpers(middle, "assert_eq!(v, vec![11]);", helpers);
        for class in classes_of(&source)? {
            if class == ExposureClass::Exposed {
                return Err(format!("{helpers}{middle}: must not be exposed"));
            }
        }
    }
    Ok(())
}

/// A type with `record` forwarding to the owner beside `reset` and `wipe`,
/// which overwrite the vector.
const BAG_WITH_ONE_FORWARDER: &str = "\n    struct Bag<'a>(&'a mut Vec<u32>);\n    impl Bag<'_> {\n        fn record(&mut self, x: u32) {\n            add(self.0, x);\n        }\n        fn reset(&mut self) {\n            *self.0 = vec![11];\n        }\n        fn wipe(v: &mut Vec<u32>) {\n            *v = vec![11];\n        }\n    }\n";

/// #18565 controls: a later loan to a callee shown to call the owner keeps
/// the credit (a renamed import of the owner, a wrapper function, a type
/// whose impl calls it).
#[test]
fn a_later_loan_to_a_forwarder_keeps_its_credit() -> Result<(), String> {
    for (helpers, middle, assertion) in [
        (
            "    use super::add as push_big;\n",
            "        push_big(&mut v, 11);\n",
            "assert_eq!(v, vec![11, 11]);",
        ),
        (
            "\n    fn add_one(v: &mut Vec<u32>) {\n        add(v, 11);\n    }\n",
            "        add_one(&mut v);\n",
            "assert_eq!(v, vec![11, 11]);",
        ),
        (
            "\n    struct Bag<'a>(&'a mut Vec<u32>);\n    impl Bag<'_> {\n        fn record(&mut self, x: u32) {\n            add(self.0, x);\n        }\n    }\n",
            "        Bag(&mut v).record(11);\n",
            "assert_eq!(v, vec![11, 11]);",
        ),
        (
            "\n    struct Bag;\n    impl Bag {\n        fn record_into(v: &mut Vec<u32>) {\n            add(v, 11);\n        }\n        fn label() -> u32 {\n            0\n        }\n    }\n",
            "        Bag::record_into(&mut v);\n",
            "assert_eq!(v, vec![11, 11]);",
        ),
    ] {
        for class in classes_of(&lib_with_helpers(middle, assertion, helpers))? {
            if class != ExposureClass::Exposed {
                return Err(format!(
                    "{helpers}{middle}: the control must stay exposed: {class:?}"
                ));
            }
        }
    }
    Ok(())
}
