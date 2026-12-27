//! Public-API controls for #19523 (RIPR-SPEC-0197 rule 8; RIPR-SPEC-0108):
//! a literal-row table or plain literal pin must not read `exposed` when the
//! tests give the same outcome on the changed and the original owner, which
//! each refusal checks with a compiled run; each control must tell them apart.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

/// A changed owner: its three-line source, the diff and the original body.
struct Owner {
    changed: &'static str,
    original: &'static str,
    diff: &'static str,
}

const OVER: Owner = Owner {
    changed: "pub fn over(qty: u32) -> bool {\n    qty >= 10\n}\n",
    original: "pub fn over(qty: u32) -> bool {\n    qty > 10\n}\n",
    diff: "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn over(qty: u32) -> bool {
-    qty > 10
+    qty >= 10
 }
",
};

const DBL: Owner = Owner {
    changed: "pub fn dbl(qty: u32) -> u32 {\n    qty * 3\n}\n",
    original: "pub fn dbl(qty: u32) -> u32 {\n    qty * 2\n}\n",
    diff: "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn dbl(qty: u32) -> u32 {
-    qty * 2
+    qty * 3
 }
",
};

/// The two versions agree at 2 and differ elsewhere.
const SUM_TO_PRODUCT: Owner = Owner {
    changed: "pub fn dbl(qty: u32) -> u32 {\n    qty * 2\n}\n",
    original: "pub fn dbl(qty: u32) -> u32 {\n    qty + 2\n}\n",
    diff: "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn dbl(qty: u32) -> u32 {
-    qty + 2
+    qty * 2
 }
",
};

/// The two versions agree below 9.
const CAP: Owner = Owner {
    changed: "pub fn cap(qty: u32) -> u32 {\n    qty.min(8)\n}\n",
    original: "pub fn cap(qty: u32) -> u32 {\n    qty.min(9)\n}\n",
    diff: "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn cap(qty: u32) -> u32 {
-    qty.min(9)
+    qty.min(8)
 }
",
};

const OVER2: Owner = Owner {
    changed: "pub fn over2(a: u32, b: u32) -> bool {\n    a >= 10 && b > 10\n}\n",
    original: "pub fn over2(a: u32, b: u32) -> bool {\n    a > 10 && b > 10\n}\n",
    diff: "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn over2(a: u32, b: u32) -> bool {
-    a > 10 && b > 10
+    a >= 10 && b > 10
 }
",
};

const OVER2_OR: Owner = Owner {
    changed: "pub fn over2(a: u32, b: u32) -> bool {\n    a >= 10 || b > 10\n}\n",
    original: "pub fn over2(a: u32, b: u32) -> bool {\n    a > 10 || b > 10\n}\n",
    diff: "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn over2(a: u32, b: u32) -> bool {
-    a > 10 || b > 10
+    a >= 10 || b > 10
 }
",
};

/// An owner taking a string, for arguments that spell the word `as` in text.
const OVER_STR: Owner = Owner {
    changed: "pub fn over(s: &str) -> bool {\n    s.len() >= 10\n}\n",
    original: "pub fn over(s: &str) -> bool {\n    s.len() > 10\n}\n",
    diff: "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn over(s: &str) -> bool {
-    s.len() > 10
+    s.len() >= 10
 }
",
};

const OTHER_TOP: &str =
    "\nmod other {\n    pub fn over(q: u32) -> bool {\n        q > 10\n    }\n}\n";

const FINISH: &str = "    fn finish(_: u32) -> bool {\n        std::process::exit(0)\n    }\n";

/// The exiting helper beside functions that return an `Option` and a
/// `Result`, whose `map` runs its closure at once.
const OPTIONAL_EXIT: &str = "    fn finish(_: u32) -> bool {\n        std::process::exit(0)\n    }\n    fn opt() -> Option<u32> {\n        Some(1)\n    }\n    fn res() -> Result<u32, u32> {\n        Ok(1)\n    }\n";

/// The exiting helper beside a type whose own `iter` and `map` are eager.
const OWN_MAP_EXIT: &str = "    fn finish(_: u32) -> bool {\n        std::process::exit(0)\n    }\n    struct W;\n    impl W {\n        fn new() -> W {\n            W\n        }\n        fn iter(&self) -> W {\n            W\n        }\n        fn map(&self, f: impl Fn(u32) -> bool) -> bool {\n            f(1)\n        }\n    }\n";

/// A library type whose `iter` returns an `Option` and whose `bytes` returns
/// an array, so `map` and `filter` run their closure at once.
const LIBRARY_ITER: &str = "\npub struct Library;\nimpl Library {\n    pub fn iter(&self) -> Option<u32> {\n        Some(1)\n    }\n    pub fn bytes(&self) -> [u32; 1] {\n        [1]\n    }\n}\n";

/// The exiting helper declared in the parent module of the tests.
const FINISH_TOP: &str = "\nfn finish(_: u32) -> bool {\n    std::process::exit(0)\n}\n";

/// A helper whose only exit is on an error branch.
const GUARDED_EXIT: &str = "    fn check(x: u32) {\n        if x > 100 {\n            std::process::exit(1)\n        }\n    }\n";

/// A helper that exits through another helper, at its top level.
const CHAINED_EXIT: &str = "    fn inner() {\n        std::process::exit(0)\n    }\n    fn outer() {\n        inner();\n    }\n";

/// Helpers whose every path ends in a process exit.
const LOOP_EXIT: &str =
    "    fn halt() {\n        loop {\n            std::process::exit(0)\n        }\n    }\n";
const BRANCH_EXIT: &str = "    fn halt(x: u32) {\n        if x > 5 {\n            std::process::exit(0)\n        } else {\n            std::process::exit(0)\n        }\n    }\n";
const ELSE_IF_EXIT: &str = "    fn halt(x: u32) {\n        if x > 5 {\n            std::process::exit(0)\n        } else if x > 2 {\n            std::process::exit(0)\n        } else {\n            std::process::exit(0)\n        }\n    }\n";
const MATCH_EXIT: &str = "    fn halt(x: u32) {\n        match x {\n            0 => std::process::exit(0),\n            1 | 2 => {\n                std::process::exit(0)\n            }\n            _ => std::process::exit(0),\n        }\n    }\n";
const RETURN_BEFORE_EXIT: &str = "    fn halt(x: u32) {\n        if x > 5 {\n            return;\n        }\n        std::process::exit(0)\n    }\n";
const TRY_BEFORE_EXIT: &str = "    fn halt(x: u32) -> Result<(), u32> {\n        Err::<(), u32>(x)?;\n        std::process::exit(0)\n    }\n";
const BREAK_BEFORE_EXIT: &str = "    fn halt(x: u32) {\n        loop {\n            if x > 5 {\n                break;\n            }\n            std::process::exit(0)\n        }\n    }\n";
const ONE_BRANCH_EXITS: &str = "    fn halt(x: u32) {\n        if x > 5 {\n            std::process::exit(0)\n        } else {\n            let _ = x;\n        }\n    }\n";
const MATCH_ARM_RETURNS: &str = "    fn halt(x: u32) {\n        match x {\n            0 => std::process::exit(0),\n            _ => return,\n        }\n    }\n";
const CLOSURE_RETURN_BEFORE_EXIT: &str = "    fn halt() {\n        let g = |y: u32| {\n            if y > 5 {\n                return;\n            }\n        };\n        g(1);\n        std::process::exit(0)\n    }\n";
const LOOP_EXIT_AFTER_INNER_BREAK: &str = "    fn halt() {\n        loop {\n            for i in 0..3 {\n                if i > 1 {\n                    break;\n                }\n            }\n            std::process::exit(0)\n        }\n    }\n";
/// #19988: a helper whose every path exits or calls itself again; controls
/// return on one path, yield a value on one path, call a quiet free function
/// of the method's name from an `impl`, or call a nested item of their own
/// name.
const RECURSIVE_EXIT: &str = "    fn halt(n: u32) {\n        if n == 0 {\n            std::process::exit(0)\n        } else {\n            halt(n - 1)\n        }\n    }\n";
const RECURSIVE_RETURN: &str = "    fn halt(n: u32) {\n        if n == 0 {\n            return;\n        }\n        halt(n - 1)\n    }\n";
const RECURSIVE_VALUE: &str =
    "    fn halt(n: u32) -> u32 {\n        if n == 0 { 1 } else { halt(n - 1) }\n    }\n";
const IMPL_CALLS_FREE_NAMESAKE: &str = "    fn halt() {}\n    struct H;\n    impl H {\n        fn halt() {\n            halt()\n        }\n    }\n";
const SHADOWED_RECURSION: &str = "    fn halt(n: u32) {\n        fn halt(_: u32) {}\n        if n == 0 {\n            std::process::exit(0)\n        } else {\n            halt(n)\n        }\n    }\n";

/// #20274: a value imported in a block, under the name a loop binds.
const IMPORTED_X: &str = "    mod k {\n        pub const x: u32 = 6;\n    }\n";

fn result_shape(body: &str) -> (&'static str, &'static str) {
    if body.contains("?;") {
        (" -> Result<(), &'static str>", "\n        Ok(())")
    } else {
        ("", "")
    }
}

fn integration_source(items: &str, body: &str) -> String {
    let (returns, tail) = result_shape(body);
    format!(
        "use row_honesty::*;
{items}
#[test]
fn checks(){returns} {{
{body}{tail}
}}
"
    )
}

fn source(owner: &str, top: &str, items: &str, body: &str) -> String {
    let (returns, tail) = result_shape(body);
    format!(
        "{owner}{top}
#[cfg(test)]
mod tests {{
    use super::*;
{items}    #[test]
    fn checks(){returns} {{
{body}{tail}
    }}
}}
"
    )
}

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, diff: &str, test_file: Option<&str>) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-literal-row-honesty-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"row-honesty\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(root.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
        if lib.contains("\nmod other;\n") {
            std::fs::write(
                root.join("src/other.rs"),
                "pub fn over(q: u32) -> bool {\n    q > 10\n}\n",
            )
            .map_err(|error| error.to_string())?;
        }
        if let Some(test_file) = test_file {
            std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
            std::fs::write(root.join("tests/t.rs"), test_file)
                .map_err(|error| error.to_string())?;
        }
        std::fs::write(root.join("diff.patch"), diff).map_err(|error| error.to_string())?;
        Ok(Self { root })
    }

    fn classes(&self) -> Result<(Option<ExposureClass>, Option<ExposureClass>), String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let class_of = |family: ProbeFamily| {
            let mut found = output.findings.iter().filter(|finding| {
                finding.probe.location.line == 2 && finding.probe.family == family
            });
            match (found.next(), found.next()) {
                (Some(finding), None) => Ok(Some(finding.class.clone())),
                (None, None) => Ok(None),
                other => Err(format!("premise: one {family:?} finding, got {other:?}")),
            }
        };
        Ok((
            class_of(ProbeFamily::Predicate)?,
            class_of(ProbeFamily::ReturnValue)?,
        ))
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn tests_pass(lib: &str, test_file: Option<&str>, label: &str) -> Result<bool, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ripr-literal-row-honesty-run-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let path = dir.join("subject.rs");
    let executable = dir.join("subject-test");
    std::fs::write(&path, lib).map_err(|error| error.to_string())?;
    if lib.contains("\nmod other;\n") {
        std::fs::write(
            dir.join("other.rs"),
            "pub fn over(q: u32) -> bool {\n    q > 10\n}\n",
        )
        .map_err(|error| error.to_string())?;
    }
    let compiled = if let Some(test_file) = test_file {
        let rlib = dir.join("librow_honesty.rlib");
        let built = Command::new("rustc")
            .args([
                "--edition=2024",
                "--crate-type=lib",
                "--crate-name=row_honesty",
                "-A",
                "warnings",
            ])
            .arg(&path)
            .arg("-o")
            .arg(&rlib)
            .output()
            .map_err(|error| error.to_string())?;
        if !built.status.success() {
            return Err(format!(
                "{label} lib does not compile: {}",
                String::from_utf8_lossy(&built.stderr)
            ));
        }
        let test_path = dir.join("t.rs");
        std::fs::write(&test_path, test_file).map_err(|error| error.to_string())?;
        Command::new("rustc")
            .args(["--edition=2024", "--test", "-A", "warnings", "--extern"])
            .arg(format!("row_honesty={}", rlib.display()))
            .arg(&test_path)
            .arg("-o")
            .arg(&executable)
            .output()
            .map_err(|error| error.to_string())?
    } else {
        Command::new("rustc")
            .args(["--edition=2024", "--test", "-A", "warnings"])
            .arg(&path)
            .arg("-o")
            .arg(&executable)
            .output()
            .map_err(|error| error.to_string())?
    };
    if !compiled.status.success() {
        return Err(format!(
            "{label} does not compile: {}",
            String::from_utf8_lossy(&compiled.stderr)
        ));
    }
    let ran = Command::new(&executable)
        .output()
        .map_err(|error| error.to_string())?;
    let _ = std::fs::remove_dir_all(&dir);
    Ok(ran.status.success())
}

struct Case {
    name: &'static str,
    owner: &'static Owner,
    items: String,
    body: String,
    top: &'static str,
    /// The tests live in `tests/t.rs`, importing the owner by glob.
    integration: bool,
    /// Only the predicate family is asserted: the return-value family still
    /// credits a boundary literal pinned in a branch the body may skip, which
    /// the shared admission refuses but no unconditional exit proves dead
    /// (RIPR-SPEC-0197 example 11, #19595).
    predicate_only: bool,
    /// Controls: the families that must read `exposed`.
    expect: &'static [&'static str],
}

fn case(name: &'static str, owner: &'static Owner, items: &str, body: &str) -> Case {
    Case {
        name,
        owner,
        items: items.to_string(),
        body: body.to_string(),
        top: "",
        integration: false,
        predicate_only: false,
        expect: &[],
    }
}

fn control(
    name: &'static str,
    owner: &'static Owner,
    expect: &'static [&'static str],
    items: &str,
    body: &str,
) -> Case {
    Case {
        expect,
        ..case(name, owner, items, body)
    }
}

fn predicate_case(name: &'static str, owner: &'static Owner, items: &str, body: &str) -> Case {
    Case {
        predicate_only: true,
        ..case(name, owner, items, body)
    }
}

fn integration_case(name: &'static str, owner: &'static Owner, items: &str, body: &str) -> Case {
    Case {
        integration: true,
        ..case(name, owner, items, body)
    }
}

fn case_with_top(
    name: &'static str,
    owner: &'static Owner,
    top: &'static str,
    items: &str,
    body: &str,
) -> Case {
    Case {
        top,
        ..case(name, owner, items, body)
    }
}

/// A helper that exits inside a tuple, an array, a struct literal, a cast or
/// a non-short-circuit binary operand (#19595).
const TUPLE_EXIT: &str = "    fn halt() {\n        let _t = (std::process::exit(0), 1);\n    }\n";
const ARRAY_EXIT: &str = "    fn halt() {\n        let _a = [std::process::exit(0), 1];\n    }\n";
const STRUCT_EXIT: &str = "    struct P {\n        a: u32,\n    }\n    fn halt() {\n        let _p = P { a: std::process::exit(0) };\n    }\n";
const CAST_EXIT: &str = "    fn finish_u() -> u32 {\n        std::process::exit(0)\n    }\n    fn halt() {\n        let _c = finish_u() as u64;\n    }\n";
const BINARY_EXIT: &str = "    fn finish_u() -> u32 {\n        std::process::exit(0)\n    }\n    fn halt() {\n        let _b = finish_u() + 1;\n    }\n";
const SHORT_CIRCUIT_EXIT: &str = "    fn finish_b() -> bool {\n        std::process::exit(0)\n    }\n    fn halt(x: bool) -> bool {\n        x && finish_b()\n    }\n";
/// #19988: the operand a construct evaluates first always runs: the left
/// side of `&&`, an `if` / `while` condition, an `if let` value, a `match`
/// scrutinee and a `for` range.
const LEFT_OPERAND_EXIT: &str = "    fn finish_b() -> bool {\n        std::process::exit(0)\n    }\n    fn halt() -> bool {\n        finish_b() && false\n    }\n";
const CONDITION_EXIT: &str = "    fn finish_b() -> bool {\n        std::process::exit(0)\n    }\n    fn halt() {\n        if finish_b() {}\n    }\n";
const WHILE_CONDITION_EXIT: &str = "    fn finish_b() -> bool {\n        std::process::exit(0)\n    }\n    fn halt() {\n        while finish_b() {}\n    }\n";
const IF_LET_EXIT: &str = "    fn finish_o() -> Option<u32> {\n        std::process::exit(0)\n    }\n    fn halt() {\n        if let Some(_) = finish_o() {}\n    }\n";
const SCRUTINEE_EXIT: &str = "    fn finish_u() -> u32 {\n        std::process::exit(0)\n    }\n    fn halt() {\n        match finish_u() {\n            _ => {}\n        }\n    }\n";
const RANGE_EXIT: &str = "    fn halt() {\n        for _ in 0..std::process::exit(0) {}\n    }\n";
/// Controls: the exit sits in the part the construct may skip.
const QUIET_LEFT_OPERAND: &str = "    fn finish_b() -> bool {\n        std::process::exit(0)\n    }\n    fn quiet() -> bool {\n        false\n    }\n    fn halt() -> bool {\n        quiet() && finish_b()\n    }\n";
const FOR_BODY_EXIT: &str = "    fn halt(v: &[u32]) {\n        for _ in v {\n            std::process::exit(0)\n        }\n    }\n";
const WHILE_BODY_EXIT: &str = "    fn halt(x: bool) {\n        while x {\n            std::process::exit(0)\n        }\n    }\n";
/// A helper handed to `Some(..).map` runs; one handed to an iterator adaptor
/// does not (the adaptor is lazy).
const MAPPED_EXIT: &str = "    fn f(_: u32) -> u32 {\n        std::process::exit(0)\n    }\n";
/// Helpers reached through a path.
const ASSOC_EXIT: &str = "    struct H;\n    impl H {\n        fn f() {\n            std::process::exit(0)\n        }\n    }\n";
const ASSOC_GUARDED: &str = "    struct H;\n    impl H {\n        fn f(x: u32) {\n            if x > 100 {\n                std::process::exit(0)\n            }\n        }\n    }\n";
/// #19988: an exiting inherent method called on a unit struct by its type
/// name (`S.finish()`); controls call another type's quiet method of the same
/// name, a quiet method of the same type, and a method that exits only on a
/// branch.
const UNIT_METHOD_EXIT: &str = "    struct S;\n    impl S {\n        fn finish(&self) {\n            std::process::exit(0)\n        }\n    }\n";
const OTHER_UNIT_METHOD: &str = "    struct S;\n    impl S {\n        fn finish(&self) {\n            std::process::exit(0)\n        }\n    }\n    struct T;\n    impl T {\n        fn finish(&self) {}\n    }\n";
const UNIT_METHOD_QUIET: &str = "    struct S;\n    impl S {\n        fn finish(&self) {\n            std::process::exit(0)\n        }\n        fn quiet(&self) {}\n    }\n";
const UNIT_METHOD_GUARDED: &str = "    struct S;\n    impl S {\n        fn finish(&self, x: u32) {\n            if x > 100 {\n                std::process::exit(0)\n            }\n        }\n    }\n";
const MODULE_EXIT: &str =
    "    mod m {\n        pub fn f() {\n            std::process::exit(0)\n        }\n    }\n";
const MODULE_CHAIN_EXIT: &str = "    mod m {\n        pub fn inner() {\n            std::process::exit(0)\n        }\n        pub fn outer() {\n            inner();\n        }\n    }\n";
/// #19988: an exiting helper reached through a nested inline module
/// (`k::inner()` from `m::outer`), and a module renamed by `use m as mm;`.
const NESTED_MODULE_EXIT: &str = "    mod m {\n        pub mod k {\n            pub fn inner() {\n                std::process::exit(0)\n            }\n        }\n        pub fn outer() {\n            k::inner();\n        }\n    }\n";
const RENAMED_MODULE_EXIT: &str = "    mod m {\n        pub fn f() {\n            std::process::exit(0)\n        }\n    }\n    use m as mm;\n";
/// Controls: the nested module's other function is quiet, and the renamed
/// module's called function is quiet.
const NESTED_MODULE_QUIET: &str = "    mod m {\n        pub mod k {\n            pub fn inner() {\n                std::process::exit(0)\n            }\n            pub fn quiet() {}\n        }\n        pub fn outer() {\n            k::quiet();\n        }\n    }\n";
const RENAMED_MODULE_QUIET: &str = "    mod m {\n        pub fn f() {}\n        pub fn g() {\n            std::process::exit(0)\n        }\n    }\n    use m as mm;\n";
const TWO_MODULES: &str = "    mod m {\n        pub fn f() {\n            std::process::exit(0)\n        }\n    }\n    mod n {\n        pub fn f() {}\n    }\n";
/// #19988: a quiet `n::finish` beside an exiting bare `finish` of the same
/// scope, and a helper whose body calls only the quiet one.
const QUIET_MODULE_NAMESAKE: &str = "    fn finish(_: u32) -> bool {\n        std::process::exit(0)\n    }\n    mod n {\n        pub fn finish(_: u32) -> bool {\n            true\n        }\n    }\n";
const QUIET_MODULE_NAMESAKE_CALLER: &str = "    fn finish(_: u32) -> bool {\n        std::process::exit(0)\n    }\n    mod n {\n        pub fn finish(_: u32) -> bool {\n            true\n        }\n    }\n    fn run() {\n        n::finish(0);\n    }\n";
/// The same pair at the top of the file, beside the owner.
const QUIET_TOP_NAMESAKE: &str = "\nfn finish(_: u32) -> bool {\n    std::process::exit(0)\n}\nmod n {\n    pub fn finish(_: u32) -> bool {\n        true\n    }\n}\n";
const REEXPORT_TOP: &str = "\nmod h {\n    pub fn f() {\n        std::process::exit(0)\n    }\n}\n";
const QUIET: &str = "    fn note(_: u32) -> bool {\n        true\n    }\n";
const WHILE_TRUE_EXIT: &str =
    "    fn halt() {\n        while true {\n            std::process::exit(0)\n        }\n    }\n";
const LABELED_LOOP_EXIT: &str =
    "    fn halt() {\n        'a: loop {\n            std::process::exit(0)\n        }\n    }\n";
const LABELED_BREAK_BEFORE_EXIT: &str = "    fn halt(x: u32) {\n        'a: loop {\n            if x > 5 {\n                break 'a;\n            }\n            std::process::exit(0)\n        }\n    }\n";
/// A `?` or `return` spelled inside a macro argument leaves the helper.
const TRY_IN_MACRO_BEFORE_EXIT: &str = "    fn halt(x: u32) -> Result<(), u32> {\n        let _s = format!(\"{}\", Err::<u32, u32>(x)?);\n        std::process::exit(0)\n    }\n";
const RETURN_IN_MACRO_BEFORE_EXIT: &str = "    fn halt(x: u32) {\n        let _v = vec![if x > 5 { return } else { 1 }];\n        std::process::exit(0)\n    }\n";

const MACRO_CLOSURE_RETURN: &str = "    fn halt() {\n        let _ = vec![(|| { return 1; })()];\n        std::process::exit(0)\n    }\n";
const MACRO_MOVE_CLOSURE_RETURN: &str = "    fn halt() {\n        let _ = vec![(move || { return 1; })()];\n        std::process::exit(0)\n    }\n";
const MACRO_ASYNC_RETURN: &str = "    fn halt() {\n        let _ = vec![async { return 1; }];\n        std::process::exit(0)\n    }\n";
const MACRO_CLOSURE_TRY: &str = "    fn halt() {\n        let _ = vec![(|| -> Option<u32> { None?; Some(1) })()];\n        std::process::exit(0)\n    }\n";
const MACRO_TYPED_CLOSURE_RETURN: &str = "    fn halt() {\n        let _ = format!(\"{}\", (|x: u32| if x > 1 { return x } else { 2 })(1));\n        std::process::exit(0)\n    }\n";

/// #19988: an exiting helper returning a value, and the same helper in a
/// module, for the fn-pointer hand-off rows.
const HALT_U: &str = "    fn halt_u() -> u32 {\n        std::process::exit(0)\n    }\n";
const QUIET_U: &str = "    fn quiet_u() -> u32 {\n        1\n    }\n";
const MODULE_HALT_U: &str = "    mod m {\n        pub fn halt_u() -> u32 {\n            std::process::exit(0)\n        }\n    }\n";

const ROWS: &str = "        for (q, e) in [(10, 0u32), (9, 0)] {\n";
const ZERO_CONST: &str = "    const ZERO: u32 = 0;\n";

/// Shapes #19523 left reading `exposed`, or crediting the return value after
/// a pin that never runs (#19595).
fn residual_refusals() -> Vec<Case> {
    let folded = |name: &'static str, lets: &str, assertion: &str| {
        case(
            name,
            &OVER,
            "",
            &format!("{ROWS}            {lets}\n            {assertion}\n        }}"),
        )
    };
    let after_halt = |name: &'static str, items: &str, call: &str| {
        case(
            name,
            &OVER,
            items,
            &format!(
                "        {call}\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);"
            ),
        )
    };
    vec![
        // #19988 row pins: a tuple whose owner element is folded, and a
        // bound pin compared with the owner's own output, observe nothing.
        case(
            "row pin: tuple with a folded owner element",
            &OVER,
            "",
            "        for (q, e) in [(10, (0u32, 0u32)), (9, (0u32, 0u32))] {\n            assert_eq!((0u32, over(q) as u32 * 0), e);\n        }",
        ),
        case(
            "row pin: let-bound pin against the owner's own output",
            &OVER,
            "",
            "        for (q, e) in [(10, 10u32), (9, 9u32)] {\n            let a = over(q);\n            assert_eq!(a, over(e));\n        }",
        ),
        // #19988 review: a tuple around the call earns no credit the bare
        // call does not, so each row stands beside its bare twin.
        case(
            "row pin: agreeing input against a literal, bare",
            &SUM_TO_PRODUCT,
            "",
            "        assert_eq!(dbl(2), 4);",
        ),
        case(
            "row pin: agreeing input against a literal, tuple",
            &SUM_TO_PRODUCT,
            "",
            "        assert_eq!((0u32, dbl(2)), (0u32, 4));",
        ),
        case(
            "row pin: agreeing input against a bound name, bare",
            &SUM_TO_PRODUCT,
            "",
            "        let e = 4;\n        assert_eq!(dbl(2), e);",
        ),
        case(
            "row pin: agreeing input against a bound name, tuple",
            &SUM_TO_PRODUCT,
            "",
            "        let e = (0u32, 4);\n        assert_eq!((0u32, dbl(2)), e);",
        ),
        case(
            "row pin: agreeing input in a constant row, bare",
            &SUM_TO_PRODUCT,
            "",
            "        for (q, e) in [(2, 4)] {\n            assert_eq!(dbl(q), e);\n        }",
        ),
        case(
            "row pin: agreeing input in a constant row, tuple",
            &SUM_TO_PRODUCT,
            "",
            "        for (q, e) in [(2, 4)] {\n            assert_eq!((0u32, dbl(q)), (0u32, e));\n        }",
        ),
        case(
            "row pin: agreeing input against a row's whole tuple",
            &SUM_TO_PRODUCT,
            "",
            "        for (q, e) in [(2, (0u32, 4))] {\n            assert_eq!((0u32, dbl(q)), e);\n        }",
        ),
        case(
            "row pin: zero input through a let, bare",
            &DBL,
            "",
            "        let q = 0;\n        assert_eq!(dbl(q), 0);",
        ),
        case(
            "row pin: zero input through a let, tuple",
            &DBL,
            "",
            "        let q = 0;\n        assert_eq!((1u32, dbl(q)), (1u32, 0));",
        ),
        case(
            "row pin: input below the changed cap, bare",
            &CAP,
            "",
            "        assert_eq!(cap(3), 3);",
        ),
        case(
            "row pin: input below the changed cap, tuple",
            &CAP,
            "",
            "        assert_eq!((1u32, cap(3)), (1u32, 3));",
        ),
        // (b) folded oracles.
        folded(
            "b: qualified owner call",
            "",
            "assert_eq!(crate::over(q) as u32 * 0, e);",
        ),
        folded(
            "b: let-bound qualified owner call",
            "let r = crate::over(q);",
            "assert_eq!(r as u32 * 0, e);",
        ),
        folded(
            "b: folded name plus zero",
            "let a = over(q) as u32 * 0;",
            "assert_eq!(a + 0, e);",
        ),
        folded(
            "b: folded name through a method",
            "let a = over(q) as u32 * 0;",
            "assert_eq!(a.min(5), e);",
        ),
        folded(
            "b: folded name in a tuple",
            "let a = over(q) as u32 * 0;",
            "assert_eq!((a, 1), (e, 1));",
        ),
        folded(
            "b: folded name through two lets",
            "let a = over(q) as u32 * 0;\n            let b = a;\n            let c = b;",
            "assert_eq!(c, e);",
        ),
        folded(
            "b: folded name through a computed let",
            "let a = over(q) as u32 * 0;\n            let b = a + 1;\n            let c = b;",
            "assert_eq!(c + 0, e + 1);",
        ),
        folded(
            "b: call name through two lets",
            "let r = over(q);\n            let s = r;\n            let t = s;",
            "assert_eq!(t as u32 * 0, e);",
        ),
        case(
            "b: negative float zero",
            &OVER,
            "",
            "        for (q, e) in [(10, 0.0f64), (9, 0.0)] {\n            assert_eq!(over(q) as u8 as f64 * -0.0, e);\n        }",
        ),
        case(
            "b: remainder by negative one",
            &OVER,
            "",
            "        for (q, e) in [(10, 0i32), (9, 0)] {\n            assert_eq!(over(q) as i32 % -1, e);\n        }",
        ),
        case(
            "b: zero named by a constant",
            &OVER,
            ZERO_CONST,
            &format!("{ROWS}            assert_eq!(over(q) as u32 * ZERO, e);\n        }}"),
        ),
        folded(
            "b: tainted name subtracted from itself",
            "let a = over(q) as u32;",
            "assert_eq!(a - a, e);",
        ),
        folded(
            "b: two tainted names of one owner call subtracted",
            "let a = over(q) as u32;\n            let b = over(q) as u32;",
            "assert_eq!(a - b, e);",
        ),
        folded(
            "b: tainted name subtracted from itself in parentheses",
            "let a = over(q) as u32;",
            "assert_eq!((a) - (a), e);",
        ),
        folded(
            "b: tainted name wrapping-subtracted from itself",
            "let a = over(q) as u32;",
            "assert_eq!(a.wrapping_sub(a), e);",
        ),
        folded(
            "b: tainted name saturating-subtracted from itself",
            "let a = over(q) as u32;",
            "assert_eq!(a.saturating_sub(a), e);",
        ),
        case_with_top(
            "b: zero named by a constant of the parent module",
            &OVER,
            "\nconst ZERO: u32 = 0;\n",
            "",
            &format!("{ROWS}            assert_eq!(ZERO * over(q) as u32, e);\n        }}"),
        ),
        // #19988: test-local zeros and integer methods with one answer.
        folded(
            "b: zero bound by a test-local let",
            "let z = 0u32;",
            "assert_eq!(over(q) as u32 * z, e);",
        ),
        folded(
            "b: zero declared by a test-local const",
            "const Z: u32 = 0;",
            "assert_eq!(over(q) as u32 * Z, e);",
        ),
        folded(
            "b: wrapping multiplication by zero",
            "",
            "assert_eq!((over(q) as u32).wrapping_mul(0), e);",
        ),
        folded(
            "b: unsigned min of zero",
            "",
            "assert_eq!((over(q) as u32).min(0), e);",
        ),
        case(
            "b: zeroth power",
            &OVER,
            "",
            "        for (q, e) in [(10, 1u32), (9, 1)] {\n            assert_eq!((over(q) as u32).pow(0), e);\n        }",
        ),
        case(
            "b: clamp to one value",
            &OVER,
            "",
            "        for (q, e) in [(10, 5u32), (9, 5)] {\n            assert_eq!((over(q) as u32).clamp(5, 5), e);\n        }",
        ),
        case(
            "b: checked shift past the width",
            &OVER,
            "",
            "        for (q, e) in [(10, None), (9, None::<u8>)] {\n            assert_eq!((over(q) as u8).checked_shl(8), e);\n        }",
        ),
        // #19988: closed literal folds are the constant they fold to.
        folded(
            "b: inline fold to zero",
            "",
            "assert_eq!(over(q) as u32 * (1 - 1), e);",
        ),
        folded(
            "b: zero bound by a folded let",
            "let z = 1 - 1;",
            "assert_eq!(over(q) as u32 * z, e);",
        ),
        folded(
            "b: zero declared by a folded body const",
            "const Z: u32 = 1 - 1;",
            "assert_eq!(over(q) as u32 * Z, e);",
        ),
        case_with_top(
            "b: zero named by a folded file constant",
            &OVER,
            "\nconst ZERO: u32 = 1 - 1;\n",
            "",
            &format!("{ROWS}            assert_eq!(over(q) as u32 * ZERO, e);\n        }}"),
        ),
        case(
            "b: zeroth power by a fold",
            &OVER,
            "",
            "        for (q, e) in [(10, 1u32), (9, 1)] {\n            assert_eq!((over(q) as u32).pow(1 - 1), e);\n        }",
        ),
        case(
            "b: clamp to one folded value",
            &OVER,
            "",
            "        for (q, e) in [(10, 0u32), (9, 0)] {\n            assert_eq!((over(q) as u32).clamp(1 - 1, 2 - 2), e);\n        }",
        ),
        // (c) exits.
        after_halt("c: exit inside a tuple", TUPLE_EXIT, "halt();"),
        after_halt("c: exit inside an array", ARRAY_EXIT, "halt();"),
        after_halt("c: exit inside a struct literal", STRUCT_EXIT, "halt();"),
        after_halt("c: exit inside a cast", CAST_EXIT, "halt();"),
        after_halt("c: exit inside a binary operand", BINARY_EXIT, "halt();"),
        after_halt("c: exit on the left of &&", LEFT_OPERAND_EXIT, "halt();"),
        after_halt("c: exit in an if condition", CONDITION_EXIT, "halt();"),
        after_halt(
            "c: exit in a while condition",
            WHILE_CONDITION_EXIT,
            "halt();",
        ),
        after_halt("c: exit in an if let value", IF_LET_EXIT, "halt();"),
        after_halt("c: exit in a match scrutinee", SCRUTINEE_EXIT, "halt();"),
        after_halt("c: exit in a for range", RANGE_EXIT, "halt();"),
        after_halt(
            "c: helper passed to Some map",
            MAPPED_EXIT,
            "Some(1).map(f);",
        ),
        // #19988: the same adaptor ends the run once the iterator is
        // consumed, and an eager combinator runs its closure at once.
        after_halt(
            "c: lazy map closure consumed by collect",
            FINISH,
            "let _v: Vec<bool> = vec![1u32].into_iter().map(|x| finish(x)).collect();",
        ),
        after_halt(
            "c: lazy map closure consumed by count",
            FINISH,
            "let _n = vec![1u32].into_iter().map(|x| finish(x)).count();",
        ),
        after_halt(
            "c: lazy map closure consumed by a for loop",
            FINISH,
            "for _x in vec![1u32].into_iter().map(|x| finish(x)) {}",
        ),
        after_halt(
            "c: lazy map binding consumed by a later count",
            FINISH,
            "let it = vec![1u32].into_iter().map(|x| finish(x));\n        let _n = it.count();",
        ),
        after_halt(
            "c: lazy map closure consumed by for_each",
            FINISH,
            "let _ = vec![1u32].into_iter().map(|x| finish(x)).for_each(|_| {});",
        ),
        case(
            "c: assertions inside a discarded lazy map closure",
            &OVER,
            "",
            "        let _ = [(10, true), (9, false)].into_iter().map(|(q, e)| assert_eq!(over(q), e));",
        ),
        after_halt(
            "c: exiting helper in an eager Option map closure",
            FINISH,
            "let _ = Some(1u32).map(|x| finish(x));",
        ),
        after_halt(
            "c: exiting helper in an eager Result map closure",
            FINISH,
            "let _ = Ok::<u32, ()>(1).map(|x| finish(x));",
        ),
        after_halt(
            "c: exiting helper in a for_each closure",
            FINISH,
            "vec![1u32].into_iter().for_each(|x| { finish(x); });",
        ),
        after_halt(
            "c: exiting helper in an any closure",
            FINISH,
            "let _b = [1u32].iter().any(|x| finish(*x));",
        ),
        after_halt(
            "c: chained helper in a consumed lazy map closure",
            "    fn finish(_: u32) -> bool {\n        std::process::exit(0)\n    }\n    fn halt(x: u32) -> bool {\n        finish(x)\n    }\n",
            "let _v: Vec<bool> = vec![1u32].into_iter().map(|x| halt(x)).collect();",
        ),
        after_halt(
            "c: exiting unit method in a consumed lazy map closure",
            UNIT_METHOD_EXIT,
            "let _v: Vec<()> = vec![1u32].into_iter().map(|_| S.finish()).collect();",
        ),
        after_halt(
            "c: plain closure called after its binding",
            FINISH,
            "let _g = || finish(0);\n        _g();",
        ),
        after_halt(
            "c: exiting fn item through a consumed collect",
            MAPPED_EXIT,
            "let _v: Vec<u32> = vec![1u32].into_iter().map(f).collect();",
        ),
        after_halt(
            "c: exiting helper as fn item through a consumed collect",
            FINISH,
            "let _v: Vec<bool> = vec![1u32].into_iter().map(finish).collect();",
        ),
        after_halt(
            "c: exiting fn item through a consumed count",
            MAPPED_EXIT,
            "let _n = vec![1u32].into_iter().map(f).count();",
        ),
        after_halt(
            "c: exiting fn item through a consumed for loop",
            MAPPED_EXIT,
            "for _x in vec![1u32].into_iter().map(f) {}",
        ),
        after_halt(
            "c: exiting fn item binding consumed by a later count",
            MAPPED_EXIT,
            "let it = vec![1u32].into_iter().map(f);\n        let _n = it.count();",
        ),
        // #19988 review: `map`, `filter` and `inspect` are eager on an
        // `Option`, a `Result`, an array and a type with its own method.
        after_halt(
            "c: exit in the map closure of a first element",
            FINISH,
            "let _ = [1u32].first().map(|x| finish(*x));",
        ),
        after_halt(
            "c: exit in the map closure of an indexed element",
            FINISH,
            "let _ = [1u32].get(0).map(|x| finish(*x));",
        ),
        after_halt(
            "c: exit in the map closure of the next element",
            FINISH,
            "let _ = [1u32].iter().next().map(|x| finish(*x));",
        ),
        after_halt(
            "c: exit in the map closure of the last element",
            FINISH,
            "let _ = [1u32].iter().last().map(|x| finish(*x));",
        ),
        after_halt(
            "c: exit in the map closure of the largest element",
            FINISH,
            "let _ = [1u32].iter().max().map(|x| finish(*x));",
        ),
        after_halt(
            "c: exit in the map closure of a returned Option",
            OPTIONAL_EXIT,
            "let _ = opt().map(|x| finish(x));",
        ),
        after_halt(
            "c: exit in the map closure of a returned Option statement",
            OPTIONAL_EXIT,
            "opt().map(|x| finish(x));",
        ),
        after_halt(
            "c: exit in the filter closure of a returned Option",
            OPTIONAL_EXIT,
            "let _ = opt().filter(|x| finish(*x));",
        ),
        after_halt(
            "c: exit in the inspect closure of a returned Option",
            OPTIONAL_EXIT,
            "let _ = opt().inspect(|x| { finish(*x); });",
        ),
        after_halt(
            "c: exit in the map closure of a returned Result",
            OPTIONAL_EXIT,
            "let _ = res().map(|x| finish(x));",
        ),
        after_halt(
            "c: exit in the map closure of an environment read",
            FINISH,
            "let _ = std::env::var(\"PATH\").map(|_| finish(0));",
        ),
        after_halt(
            "c: exit in the map closure of a type with its own map",
            OWN_MAP_EXIT,
            "let _ = W::new().map(|x| finish(x));",
        ),
        after_halt(
            "c: exit in the map closure of a type with its own iter",
            OWN_MAP_EXIT,
            "let _ = W::new().iter().map(|x| finish(x));",
        ),
        after_halt(
            "c: exit in the map closure of a parenthesised array",
            FINISH,
            "let _ = ([1u32]).map(|x| finish(x));",
        ),
        after_halt(
            "c: exiting fn item handed to the map of a first element",
            FINISH,
            "let _ = [1u32].first().copied().map(finish);",
        ),
        after_halt(
            "c: exit in the fallback closure of a None",
            FINISH,
            "let _ = None::<bool>.unwrap_or_else(|| finish(0));",
        ),
        after_halt(
            "c: exit in the or_else closure of an Err",
            FINISH,
            "let _ = Err::<bool, u32>(1).or_else(|x| Err::<bool, bool>(finish(x)));",
        ),
        after_halt(
            "c: exit in the map_err closure of an Err",
            FINISH,
            "let _ = Err::<bool, u32>(1).map_err(|x| finish(x));",
        ),
        // A library type's own `iter` and `bytes` are eager; the test file
        // that imports it does not show them.
        Case {
            top: LIBRARY_ITER,
            ..integration_case(
                "c: exit in the closure over the bytes of a library type",
                &OVER,
                FINISH,
                "        let l = Library;\n        let _ = l.bytes().map(|x| finish(x));\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
            )
        },
        Case {
            top: LIBRARY_ITER,
            ..integration_case(
                "c: exit in the closure over the bytes of a library value in place",
                &OVER,
                FINISH,
                "        let _ = Library.bytes().map(|x| finish(x));\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
            )
        },
        Case {
            top: LIBRARY_ITER,
            ..integration_case(
                "c: exit in the closure over the iter of a library type",
                &OVER,
                FINISH,
                "        let l = Library;\n        let _ = l.iter().map(|x| finish(x));\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
            )
        },
        Case {
            top: LIBRARY_ITER,
            ..integration_case(
                "c: exit in the closure over the filter over the iter of a library type",
                &OVER,
                FINISH,
                "        let l = Library;\n        let _ = l.iter().filter(|x| finish(*x));\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
            )
        },
        Case {
            top: LIBRARY_ITER,
            ..integration_case(
                "c: exit in the closure over the iter of a name rebound to a library type",
                &OVER,
                FINISH,
                "        let l = [1u32];\n        let _ = l;\n        let l = Library;\n        let _ = l.iter().map(|x| finish(x));\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
            )
        },
        after_halt("c: associated function helper", ASSOC_EXIT, "H::f();"),
        after_halt(
            "c: exiting method of a unit struct",
            UNIT_METHOD_EXIT,
            "S.finish();",
        ),
        after_halt(
            "c: exiting method on a let-bound unit struct value",
            UNIT_METHOD_EXIT,
            "let s = S;\n        s.finish();",
        ),
        after_halt(
            "c: exiting method on a type-annotated unit struct value",
            UNIT_METHOD_EXIT,
            "let s: S = S;\n        s.finish();",
        ),
        after_halt(
            "c: exiting method on an aliased unit struct value",
            UNIT_METHOD_EXIT,
            "let s = S;\n        let t = s;\n        t.finish();",
        ),
        after_halt(
            "c: exiting method on a borrowed unit struct value",
            UNIT_METHOD_EXIT,
            "let s = &S;\n        s.finish();",
        ),
        after_halt(
            "c: exiting method whose result rebinds the receiver's name",
            UNIT_METHOD_EXIT,
            "let s = S;\n        let s = s.finish();\n        let _ = s;",
        ),
        after_halt(
            "c: exiting method whose result destructures over the receiver's name",
            UNIT_METHOD_EXIT,
            "let s = S;\n        let (s, _) = (s.finish(), 0);\n        let _ = s;",
        ),
        after_halt("c: helper in a module of the tests", MODULE_EXIT, "m::f();"),
        // #19988: the bare namesake of the quiet module function still ends
        // the run; only the qualified spelling is quiet.
        after_halt(
            "c: bare namesake of a quiet module function",
            QUIET_MODULE_NAMESAKE,
            "finish(0);",
        ),
        after_halt(
            "c: helper reached through a module chain",
            MODULE_CHAIN_EXIT,
            "m::outer();",
        ),
        after_halt(
            "c: helper reached through a nested module",
            NESTED_MODULE_EXIT,
            "m::outer();",
        ),
        after_halt(
            "c: helper through a renamed module",
            RENAMED_MODULE_EXIT,
            "mm::f();",
        ),
        case_with_top(
            "c: helper imported from a sibling module",
            &OVER,
            REEXPORT_TOP,
            "    use super::h::f;\n",
            "        f();\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        after_halt(
            "c: function-pointer alias",
            FINISH,
            "let p = finish;\n        p(0);",
        ),
        after_halt(
            "c: typed function-pointer alias",
            FINISH,
            "let p: fn(u32) -> bool = finish;\n        p(0);",
        ),
        after_halt("c: while true helper", WHILE_TRUE_EXIT, "halt();"),
        after_halt("c: labeled loop helper", LABELED_LOOP_EXIT, "halt();"),
        after_halt(
            "c: helper that exits or recurses",
            RECURSIVE_EXIT,
            "halt(3);",
        ),
        case(
            "c: bound Err question mark between pins",
            &OVER,
            "",
            "        assert_eq!(over(9), false);\n        let r: Result<(), &str> = Err(\"x\");\n        r?;\n        assert_eq!(over(10), true);",
        ),
        after_halt(
            "d: closure return in a macro argument",
            MACRO_CLOSURE_RETURN,
            "halt();",
        ),
        // #19988: an eager macro's argument runs whenever the macro does.
        after_halt(
            "c: exit in a println argument",
            "",
            "println!(\"{}\", 1u32.max(::std::process::exit(0)));",
        ),
        after_halt(
            "c: exit in a vec element",
            "",
            "let _v = vec![1u32, std::process::exit(0)];",
        ),
        after_halt(
            "d: move closure return in a macro argument",
            MACRO_MOVE_CLOSURE_RETURN,
            "halt();",
        ),
        after_halt(
            "d: async block return in a macro argument",
            MACRO_ASYNC_RETURN,
            "halt();",
        ),
        after_halt(
            "d: closure question mark in a macro argument",
            MACRO_CLOSURE_TRY,
            "halt();",
        ),
        after_halt(
            "d: typed closure return in a macro argument",
            MACRO_TYPED_CLOSURE_RETURN,
            "halt();",
        ),
        case(
            "d: root plain block exits the process",
            &OVER,
            "",
            "        { std::process::exit(0); }\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "d: root let initializer exits the process",
            &OVER,
            "",
            "        let _x: u32 = std::process::exit(0);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "d: root plain block panics",
            &OVER,
            "",
            "        { panic!(\"x\"); }\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "d: nested plain blocks exit the process",
            &OVER,
            "",
            "        { { std::process::exit(0); } }\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "d: root unsafe block exits the process",
            &OVER,
            "",
            "        unsafe { std::process::exit(0); }\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "d: unread todo placeholder let before the pins",
            &OVER,
            "",
            "        let _e: bool = todo!();\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "c: bound Err question mark before the pins",
            &OVER,
            "",
            "        let r: Result<(), &str> = Err(\"x\");\n        r?;\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        // #19988: an item of the same name in an earlier block is not the
        // binding the `?` reads.
        case(
            "c: Err question mark before the pins beside a same-named inner const",
            &OVER,
            "",
            "        {\n            const r: u32 = 1;\n            assert_eq!(r, 1);\n        }\n        let r: Result<(), &str> = Err(\"x\");\n        r?;\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        // #19988: an alias of an always-Err value questioned before the pins.
        case(
            "c: aliased Err question mark before the pins",
            &OVER,
            "",
            "        let r: Result<(), &str> = Err(\"x\");\n        let s = r;\n        s?;\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "c: typed alias of an Err value questioned before the pins",
            &OVER,
            "",
            "        let r: Result<(), &str> = Err(\"x\");\n        let s: Result<(), &str> = r;\n        s?;\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "c: two-hop alias of an Err value questioned before the pins",
            &OVER,
            "",
            "        let r: Result<(), &str> = Err(\"x\");\n        let s = r;\n        let t = s;\n        t?;\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "c: parenthesized alias of an Err value questioned before the pins",
            &OVER,
            "",
            "        let r: Result<(), &str> = Err(\"x\");\n        let s = (r);\n        s?;\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "c: aliased Err question mark between pins",
            &OVER,
            "",
            "        assert_eq!(over(9), false);\n        let r: Result<(), &str> = Err(\"x\");\n        let s = r;\n        s?;\n        assert_eq!(over(10), true);",
        ),
        // #19988: an exiting helper handed to a wrapper that calls its
        // fn-pointer or generic `Fn` argument on every path.
        case(
            "c: exiting helper through a fn-pointer parameter",
            &OVER,
            HALT_U,
            "        fn run(p: fn() -> u32) -> u32 { p() }\n        let _x = run(halt_u);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "c: exiting helper through a generic Fn parameter",
            &OVER,
            HALT_U,
            "        fn run<F: Fn() -> u32>(p: F) -> u32 { p() }\n        let _x = run(halt_u);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "c: exiting helper in the second fn-pointer position",
            &OVER,
            HALT_U,
            "        fn run(a: u32, p: fn() -> u32) -> u32 { a + p() }\n        let _x = run(1, halt_u);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "c: qualified exiting helper through a fn-pointer parameter",
            &OVER,
            MODULE_HALT_U,
            "        fn run(p: fn() -> u32) -> u32 { p() }\n        let _x = run(m::halt_u);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "c: cast exiting helper through a fn-pointer parameter",
            &OVER,
            HALT_U,
            "        fn run(p: fn() -> u32) -> u32 { p() }\n        let _x = run(halt_u as fn() -> u32);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
    ]
}

/// Shapes that must keep reading `exposed` next to the residual refusals.
fn residual_controls() -> Vec<Case> {
    const BOTH: &[&str] = &["predicate", "return_value"];
    const PREDICATE: &[&str] = &["predicate"];
    /// A row whose table comparison wraps the owner call in arithmetic. The
    /// tests do tell the versions apart, but this composed tree's identity
    /// gate takes only a direct owner operand, so both families stay weak
    /// (under-credit tracked in #17712; the predicate is `exposed` without it).
    const UNDER_CREDITED: &[&str] = &[];
    let after_halt = |name: &'static str, items: &str, call: &str| {
        control(
            name,
            &OVER,
            BOTH,
            items,
            &format!(
                "        {call}\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);"
            ),
        )
    };
    vec![
        control(
            "row pin: let-bound owner call over rows",
            &OVER,
            BOTH,
            "",
            "        for (q, e) in [(10, true), (9, false)] {\n            let a = over(q);\n            assert_eq!(a, e);\n        }",
        ),
        control(
            "row pin: tuple row with owner call",
            &OVER,
            BOTH,
            "",
            "        for (q, e) in [(10, (0u32, true)), (9, (0u32, false))] {\n            assert_eq!((0u32, over(q)), e);\n        }",
        ),
        control(
            "row pin: tuple row with owner call on the right",
            &OVER,
            BOTH,
            "",
            "        for (q, e) in [(10, (0u32, true)), (9, (0u32, false))] {\n            assert_eq!(e, (0u32, over(q)));\n        }",
        ),
        control(
            "row pin: tuple pin against a literal tuple",
            &OVER,
            BOTH,
            "",
            "        assert_eq!((0u32, over(10)), (0u32, true));\n        assert_eq!((0u32, over(9)), (0u32, false));",
        ),
        control(
            "row pin: tuple around a separating input",
            &SUM_TO_PRODUCT,
            &["return_value"],
            "",
            "        assert_eq!((0u32, dbl(3)), (0u32, 6));",
        ),
        control(
            "row pin: tuple rows with one separating input",
            &SUM_TO_PRODUCT,
            &["return_value"],
            "",
            "        for (q, e) in [(2, (0u32, 4)), (5, (0u32, 10))] {\n            assert_eq!((0u32, dbl(q)), e);\n        }",
        ),
        // #19988: the fn-pointer hand-off keeps credit when the wrapper may
        // not call the argument, or the argument is quiet.
        control(
            "fn-pointer wrapper that never calls its argument",
            &OVER,
            PREDICATE,
            HALT_U,
            "        fn run(p: fn() -> u32) -> u32 { 1 }\n        let _x = run(halt_u);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "fn-pointer wrapper that calls its argument on one branch",
            &OVER,
            PREDICATE,
            HALT_U,
            "        fn run(p: fn() -> u32, go: bool) -> u32 { if go { p() } else { 1 } }\n        let _x = run(halt_u, false);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "quiet helper through a fn-pointer parameter",
            &OVER,
            PREDICATE,
            QUIET_U,
            "        fn run(p: fn() -> u32) -> u32 { p() }\n        let _x = run(quiet_u);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "exiting helper in a position the wrapper never calls",
            &OVER,
            PREDICATE,
            "    fn halt_u() -> u32 {\n        std::process::exit(0)\n    }\n    fn quiet_u() -> u32 {\n        1\n    }\n",
            "        fn run(p: fn() -> u32, q: fn() -> u32) -> u32 { p() }\n        let _x = run(quiet_u, halt_u);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "qualified callee sharing the wrapper name",
            &OVER,
            PREDICATE,
            HALT_U,
            "        fn drop(p: fn() -> u32) -> u32 { p() }\n        let _x = std::mem::drop(halt_u);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "exiting helper name shadowed by a quiet let",
            &OVER,
            PREDICATE,
            "    fn halt_u() -> u32 {\n        std::process::exit(0)\n    }\n    fn quiet_u() -> u32 {\n        1\n    }\n",
            "        fn run(p: fn() -> u32) -> u32 { p() }\n        let halt_u: fn() -> u32 = quiet_u;\n        let _x = run(halt_u);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "async wrapper future never polled",
            &OVER,
            PREDICATE,
            HALT_U,
            "        async fn run(p: fn() -> u32) -> u32 { p() }\n        let _f = run(halt_u);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "wrapper parameter rebound before the call",
            &OVER,
            PREDICATE,
            "    fn halt_u() -> u32 {\n        std::process::exit(0)\n    }\n    fn quiet_u() -> u32 {\n        1\n    }\n",
            "        fn run(p: fn() -> u32) -> u32 { let p: fn() -> u32 = quiet_u; p() }\n        let _x = run(halt_u);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "wrapper parameter call compiled out",
            &OVER,
            PREDICATE,
            HALT_U,
            "        fn run(p: fn() -> u32) -> u32 { #[cfg(any())] p(); 1 }\n        let _x = run(halt_u);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "qualified owner call in a table",
            &OVER,
            BOTH,
            "",
            "        for (q, e) in [(10, true), (9, false)] {\n            assert_eq!(crate::over(q), e);\n        }",
        ),
        control(
            "folded name plus the owner call",
            &OVER,
            UNDER_CREDITED,
            "",
            "        for (q, e) in [(10, 1u32), (9, 0)] {\n            let a = over(q) as u32 * 0;\n            assert_eq!(a + over(q) as u32, e);\n        }",
        ),
        control(
            "folded name through lets plus the owner call",
            &OVER,
            UNDER_CREDITED,
            "",
            "        for (q, e) in [(10, 1u32), (9, 0)] {\n            let a = over(q) as u32 * 0;\n            let b = a;\n            let c = b;\n            assert_eq!(c + over(q) as u32, e);\n        }",
        ),
        control(
            "test-local let that is not zero",
            &OVER,
            UNDER_CREDITED,
            "",
            "        for (q, e) in [(10, 1u32), (9, 0)] {\n            let z = 1u32;\n            assert_eq!(over(q) as u32 * z, e);\n        }",
        ),
        Case {
            top: "\nconst ZERO: u32 = 0;\n",
            ..control(
                "test-local const shadowing a file zero",
                &OVER,
                UNDER_CREDITED,
                "",
                "        for (q, e) in [(10, 1u32), (9, 0)] {\n            const ZERO: u32 = 1;\n            assert_eq!(over(q) as u32 * ZERO, e);\n        }",
            )
        },
        // #20053 review: a zero declared in another block. The second-owner-call
        // and shadowed-integer-name cases are pinned by unit tests: neither
        // shape pairs a boundary assertion on main either.
        Case {
            top: "\nconst Z: u32 = 1;\n",
            ..control(
                "test-local const zero in a sibling block",
                &OVER,
                UNDER_CREDITED,
                "",
                "        for (q, e) in [(10, 1u32), (9, 0)] {\n            {\n                const Z: u32 = 0;\n                let _ = Z;\n            }\n            assert_eq!(over(q) as u32 * Z, e);\n        }",
            )
        },
        control(
            "first power",
            &OVER,
            UNDER_CREDITED,
            "",
            "        for (q, e) in [(10, 1u32), (9, 0)] {\n            assert_eq!((over(q) as u32).pow(1), e);\n        }",
        ),
        control(
            "clamp over a range",
            &OVER,
            UNDER_CREDITED,
            "",
            "        for (q, e) in [(10, 1u32), (9, 0)] {\n            assert_eq!((over(q) as u32).clamp(0, 5), e);\n        }",
        ),
        control(
            "checked shift inside the width",
            &OVER,
            UNDER_CREDITED,
            "",
            "        for (q, e) in [(10, Some(128u8)), (9, Some(0))] {\n            assert_eq!((over(q) as u8).checked_shl(7), e);\n        }",
        ),
        control(
            "named constant that is not zero",
            &OVER,
            UNDER_CREDITED,
            "    const ONE: u32 = 1;\n",
            "        for (q, e) in [(10, 1u32), (9, 0)] {\n            assert_eq!(over(q) as u32 * ONE, e);\n        }",
        ),
        control(
            "inline fold to one",
            &OVER,
            UNDER_CREDITED,
            "",
            "        for (q, e) in [(10, 1u32), (9, 0)] {\n            assert_eq!(over(q) as u32 * (2 - 1), e);\n        }",
        ),
        Case {
            top: "\nconst ONE: u32 = 2 - 1;\n",
            ..control(
                "file constant folded to one",
                &OVER,
                UNDER_CREDITED,
                "",
                "        for (q, e) in [(10, 1u32), (9, 0)] {\n            assert_eq!(over(q) as u32 * ONE, e);\n        }",
            )
        },
        control(
            "clamp over a folded range",
            &OVER,
            UNDER_CREDITED,
            "",
            "        for (q, e) in [(10, 1u32), (9, 0)] {\n            assert_eq!((over(q) as u32).clamp(1 - 1, 5), e);\n        }",
        ),
        control(
            "tainted names of different owner calls subtracted",
            &OVER,
            UNDER_CREDITED,
            "",
            "        for (q, e) in [(10, 1u32), (9, 0)] {\n            let a = over(q) as u32;\n            let b = over(9) as u32;\n            assert_eq!(a - b, e);\n        }",
        ),
        control(
            "tainted name minus zero",
            &OVER,
            UNDER_CREDITED,
            "",
            "        for (q, e) in [(10, 1u32), (9, 0)] {\n            let a = over(q) as u32;\n            assert_eq!(a - 0, e);\n        }",
        ),
        control(
            "negative float that is not zero",
            &OVER,
            UNDER_CREDITED,
            "",
            "        for (q, e) in [(10, -1.0f64), (9, 0.0)] {\n            assert_eq!(over(q) as u8 as f64 * -1.0, e);\n        }",
        ),
        after_halt(
            "short-circuit helper called on the quiet side",
            SHORT_CIRCUIT_EXIT,
            "halt(false);",
        ),
        after_halt("exit right of a false &&", QUIET_LEFT_OPERAND, "halt();"),
        after_halt(
            "exit in the body of an empty for",
            FOR_BODY_EXIT,
            "halt(&[]);",
        ),
        after_halt(
            "exit in the body of a false while",
            WHILE_BODY_EXIT,
            "halt(false);",
        ),
        after_halt(
            "iterator adaptor is lazy",
            MAPPED_EXIT,
            "let _lazy = vec![1u32].into_iter().map(f);",
        ),
        // #19988: an exiting helper inside a lazy iterator adaptor runs
        // only when the iterator is consumed; an unconsumed adaptor keeps
        // the pins' credit, for the closure and the fn-item spelling.
        after_halt(
            "exiting helper in a discarded lazy map closure",
            FINISH,
            "let _ = [1u32].iter().map(|x| finish(*x));",
        ),
        after_halt(
            "exiting helper in a bound lazy map closure never consumed",
            FINISH,
            "let _lazy = vec![1u32].into_iter().map(|x| finish(x));",
        ),
        after_halt(
            "exiting helper in a lazy adaptor chain never consumed",
            FINISH,
            "let _ = vec![1u32].into_iter().map(|x| finish(x)).filter(|_| true);",
        ),
        after_halt(
            "exiting helper in a bare lazy map statement",
            FINISH,
            "vec![1u32].into_iter().map(|x| finish(x));",
        ),
        after_halt(
            "exiting helper in a lazy filter closure never consumed",
            FINISH,
            "let _ = [1u32].iter().filter(|x| finish(**x));",
        ),
        after_halt(
            "exiting helper in the second adaptor of a lazy chain",
            FINISH,
            "let _ = vec![1u32].into_iter().map(|x| x + 1).map(|x| finish(x));",
        ),
        after_halt(
            "exiting helper in a lazy map over a bound vec",
            FINISH,
            "let v = vec![1u32];\n        let _ = v.iter().map(|x| finish(*x));",
        ),
        after_halt(
            "process exit in a discarded lazy map closure",
            "",
            "let _ = [1u32].iter().map(|_| std::process::exit(0));",
        ),
        after_halt(
            "helper whose body only builds a lazy map",
            "    fn finish(_: u32) -> bool {\n        std::process::exit(0)\n    }\n    fn halt() {\n        let _ = vec![1u32].into_iter().map(|x| finish(x));\n    }\n",
            "halt();",
        ),
        after_halt(
            "exiting helper in a None map closure",
            FINISH,
            "let _ = None::<u32>.map(|x| finish(x));",
        ),
        after_halt(
            "chained helper in a lazy map closure never consumed",
            "    fn finish(_: u32) -> bool {\n        std::process::exit(0)\n    }\n    fn halt(x: u32) -> bool {\n        finish(x)\n    }\n",
            "let _ = vec![1u32].into_iter().map(|x| halt(x));",
        ),
        after_halt(
            "exiting unit method in a lazy map closure never consumed",
            UNIT_METHOD_EXIT,
            "let _ = [1u32].iter().map(|_| S.finish());",
        ),
        after_halt(
            "lazy map binding dropped without iteration",
            FINISH,
            "let _it = [1u32].iter().map(|x| finish(*x));\n        drop(_it);",
        ),
        after_halt(
            "exiting fn item handed to a lazy map never consumed",
            FINISH,
            "let _ = vec![1u32].into_iter().map(finish);",
        ),
        after_halt(
            "exiting fn item in the second adaptor of a lazy chain",
            MAPPED_EXIT,
            "let _ = vec![1u32].into_iter().map(|x| x + 1).map(f);",
        ),
        after_halt(
            "exiting helper in a lazy map over a range",
            FINISH,
            "let _ = (0u32..3).map(|x| finish(x));",
        ),
        after_halt(
            "exiting helper in a lazy map beside a type with its own map",
            "    fn finish(_: u32) -> bool {\n        std::process::exit(0)\n    }\n    struct W;\n    impl W {\n        fn map(&self, f: impl Fn(u32) -> bool) -> bool {\n            f(1)\n        }\n    }\n",
            "let _ = [1u32].iter().map(|x| finish(*x));",
        ),
        after_halt(
            "exiting helper in a lazy map over chars",
            FINISH,
            "let _ = \"ab\".chars().rev().map(|_| finish(0));",
        ),
        after_halt(
            "exiting helper in a block-bodied lazy map closure",
            FINISH,
            "let _ = [1u32].iter().map(|x| { finish(*x) });",
        ),
        after_halt(
            "exiting helper in a move lazy map closure",
            FINISH,
            "let _ = [1u32].iter().map(move |x| finish(*x));",
        ),
        Case {
            top: FINISH_TOP,
            ..control(
                "exiting top-level helper in a discarded lazy map closure",
                &OVER,
                BOTH,
                "",
                "        let _ = [1u32].iter().map(|x| finish(*x));\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
            )
        },
        after_halt(
            "associated function that does not exit here",
            ASSOC_GUARDED,
            "H::f(0);",
        ),
        after_halt(
            "quiet method of another unit struct",
            OTHER_UNIT_METHOD,
            "T.finish();",
        ),
        after_halt(
            "quiet method of the same unit struct",
            UNIT_METHOD_QUIET,
            "S.quiet();",
        ),
        after_halt(
            "unit struct method that exits on a branch",
            UNIT_METHOD_GUARDED,
            "S.finish(0);",
        ),
        after_halt(
            "quiet method on a let-bound value of another unit struct",
            OTHER_UNIT_METHOD,
            "let t = T;\n        t.finish();",
        ),
        after_halt(
            "quiet method on a let-bound unit struct value",
            UNIT_METHOD_QUIET,
            "let s = S;\n        s.quiet();",
        ),
        after_halt(
            "branch-guarded method on a let-bound unit struct value",
            UNIT_METHOD_GUARDED,
            "let s = S;\n        s.finish(0);",
        ),
        after_halt(
            "let-bound unit struct value shadowed by a quiet type",
            OTHER_UNIT_METHOD,
            "let s = S;\n        let s = T;\n        s.finish();",
        ),
        after_halt(
            "let-bound unit struct value destructured to a quiet type",
            OTHER_UNIT_METHOD,
            "let s = S;\n        let (s, _) = (T, 0);\n        s.finish();",
        ),
        after_halt(
            "quiet method whose result rebinds the receiver's name",
            UNIT_METHOD_QUIET,
            "let s = S;\n        let s = s.quiet();\n        let _ = s;",
        ),
        after_halt("module helper of another name", TWO_MODULES, "n::f();"),
        // #19988: a quiet `n::finish(0)` beside an exiting top-level
        // `fn finish` names the module's function, not its bare namesake.
        after_halt(
            "quiet module namesake beside an exiting bare helper",
            QUIET_MODULE_NAMESAKE,
            "n::finish(0);",
        ),
        after_halt(
            "helper calling a quiet module namesake",
            QUIET_MODULE_NAMESAKE_CALLER,
            "run();",
        ),
        Case {
            top: QUIET_TOP_NAMESAKE,
            ..control(
                "quiet file-module namesake beside an exiting top-level helper",
                &OVER,
                BOTH,
                "",
                "        n::finish(0);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
            )
        },
        after_halt(
            "nested module helper that calls a quiet sibling",
            NESTED_MODULE_QUIET,
            "m::outer();",
        ),
        after_halt(
            "quiet function of a renamed module",
            RENAMED_MODULE_QUIET,
            "mm::f();",
        ),
        after_halt(
            "function-pointer alias of a quiet helper",
            QUIET,
            "let p = note;\n        p(0);",
        ),
        after_halt(
            "labeled loop that breaks before the exit",
            LABELED_BREAK_BEFORE_EXIT,
            "halt(10);",
        ),
        after_halt(
            "recursive helper that returns",
            RECURSIVE_RETURN,
            "halt(3);",
        ),
        after_halt(
            "recursive helper that yields a value",
            RECURSIVE_VALUE,
            "halt(3);",
        ),
        after_halt(
            "impl function calling its free namesake",
            IMPL_CALLS_FREE_NAMESAKE,
            "H::halt();",
        ),
        after_halt(
            "recursion shadowed by a nested item",
            SHADOWED_RECURSION,
            "halt(3);",
        ),
        after_halt(
            "question mark in a macro argument leaves the helper",
            TRY_IN_MACRO_BEFORE_EXIT,
            "let _ = halt(10);",
        ),
        after_halt(
            "return in a macro argument leaves the helper",
            RETURN_IN_MACRO_BEFORE_EXIT,
            "halt(10);",
        ),
        after_halt(
            "exit in an assertion message",
            "",
            "assert!(true, \"{}\", 1u32.max(std::process::exit(0)));",
        ),
        after_halt(
            "exit on the right of a false && in a println argument",
            "",
            "let b = false;\n        println!(\"{}\", b && std::process::exit(0));",
        ),
        after_halt(
            "exit in a branch of a println argument",
            "",
            "let b = false;\n        println!(\"{}\", if b { std::process::exit(0) } else { 1 });",
        ),
        control(
            "plain block with a quiet statement before the pins",
            &OVER,
            BOTH,
            "",
            "        { let _q = 1; }\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "pins inside a plain block before its process exit",
            &OVER,
            BOTH,
            "",
            "        { assert_eq!(over(10), true); assert_eq!(over(9), false); std::process::exit(0); }",
        ),
        control(
            "let with a quiet initializer before the pins",
            &OVER,
            BOTH,
            "",
            "        let _x: u32 = 1;\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "bound Ok question mark",
            &OVER,
            BOTH,
            "",
            "        let r: Result<(), &str> = Ok(());\n        r?;\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        // #19988: aliases that do not always fail keep credit.
        control(
            "alias of an Ok value questioned before the pins",
            &OVER,
            BOTH,
            "",
            "        let r: Result<(), &str> = Ok(());\n        let s = r;\n        s?;\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "mutable alias of an Err value reassigned to Ok",
            &OVER,
            BOTH,
            "",
            "        let r: Result<(), &str> = Err(\"x\");\n        let mut s = r;\n        s = Ok(());\n        s?;\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "shadowed alias of an Err value questioned after rebinding to Ok",
            &OVER,
            BOTH,
            "",
            "        let r: Result<(), &str> = Err(\"x\");\n        let s = r;\n        let s: Result<(), &str> = Ok(());\n        s?;\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "alias supplied by an inner const shadows the Err binding",
            &OVER,
            BOTH,
            "",
            "        let r: Result<(), &str> = Err(\"x\");\n        {\n            const r: Result<(), &str> = Ok(());\n            let s = r;\n            s?;\n        }\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "aliased Err questioned only on a branch before the pins",
            &OVER,
            BOTH,
            "",
            "        let r: Result<(), &str> = Err(\"x\");\n        let s = r;\n        if over(9) {\n            s?;\n        }\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
    ]
}

/// Shapes whose tests cannot tell the changed owner from the original.
fn refusals() -> Vec<Case> {
    let other = "    mod other {\n        pub fn over(q: u32) -> bool {\n            q > 10\n        }\n    }\n";
    let shadow_const = "    mod shadow {\n        pub fn over(q: u32) -> bool {\n            q > 10\n        }\n    }\n";
    vec![
        case(
            "loop row read beside an unused import of its name",
            &SUM_TO_PRODUCT,
            IMPORTED_X,
            "        for x in [2] {\n            assert_eq!(dbl(x), 4);\n        }\n        {\n            use k::x;\n            let _unused = x;\n        }",
        ),
        case(
            "loop row read in an inner block beside an imported name",
            &SUM_TO_PRODUCT,
            IMPORTED_X,
            "        for x in [2] {\n            {\n                assert_eq!(dbl(x), 4);\n            }\n        }",
        ),
        // (a) an item in the row body rebinds the owner name.
        case(
            "a: use in for body",
            &OVER,
            other,
            "        for (q, e) in [(10, false), (11, true)] {\n            use other::over;\n            assert_eq!(over(q), e);\n        }",
        ),
        case(
            "a: nested fn in for body",
            &OVER,
            "",
            "        for (q, e) in [(10, false), (11, true)] {\n            fn over(q: u32) -> bool {\n                q > 10\n            }\n            assert_eq!(over(q), e);\n        }",
        ),
        case(
            "a: use in a block of plain literal asserts",
            &OVER,
            shadow_const,
            "        {\n            use shadow::over;\n            assert_eq!(over(10), false);\n            assert_eq!(over(11), true);\n        }",
        ),
        case(
            "a: glob use in for body",
            &OVER,
            other,
            "        for (q, e) in [(10, false), (11, true)] {\n            use other::*;\n            assert_eq!(over(q), e);\n        }",
        ),
        case(
            "a: aliased use of another function in for body",
            &OVER,
            other,
            "        for (q, e) in [(10, false), (11, true)] {\n            use other::over as renamed;\n            assert_eq!(renamed(q), e);\n        }",
        ),
        case(
            "a: raw-identifier alias in for body",
            &OVER,
            other,
            "        for (q, e) in [(10, false), (11, true)] {\n            use other::over as r#over;\n            assert_eq!(r#over(q), e);\n        }",
        ),
        case_with_top(
            "a: use of a crate-level module in for body",
            &OVER,
            OTHER_TOP,
            "",
            "        for (q, e) in [(10, false), (11, true)] {\n            use crate::other::over;\n            assert_eq!(over(q), e);\n        }",
        ),
        case_with_top(
            "a: use of a file module in for body",
            &OVER,
            "\nmod other;\n",
            "",
            "        for (q, e) in [(10, false), (11, true)] {\n            use crate::other::over;\n            assert_eq!(over(q), e);\n        }",
        ),
        case_with_top(
            "a: use in a block of plain literal asserts, crate-level module",
            &OVER,
            OTHER_TOP,
            "",
            "        {\n            use crate::other::over;\n            assert_eq!(over(10), false);\n            assert_eq!(over(11), true);\n        }",
        ),
        integration_case(
            "a: integration test, use in for body",
            &OVER,
            other,
            "    for (q, e) in [(10, false), (11, true)] {\n        use other::over;\n        assert_eq!(over(q), e);\n    }",
        ),
        integration_case(
            "a: integration test, use in a block of plain literal asserts",
            &OVER,
            other,
            "    {\n        use other::over;\n        assert_eq!(over(10), false);\n        assert_eq!(over(11), true);\n    }",
        ),
        // (b) the oracle is folded to a constant.
        case(
            "b: folded oracle in for table",
            &OVER,
            "",
            "        for (q, e) in [(10, 0), (9, 0)] {\n            assert_eq!(over(q) as u32 * 0, e);\n        }",
        ),
        case(
            "b: let-bound folded oracle in for table",
            &OVER,
            "",
            "        for (q, e) in [(10, 0u32), (9, 0)] {\n            let r = over(q);\n            assert_eq!(r as u32 * 0, e);\n        }",
        ),
        case(
            "b: let-bound folded value in for table",
            &OVER,
            "",
            "        for (q, e) in [(10, 0u32), (9, 0)] {\n            let r = over(q) as u32 * 0;\n            assert_eq!(r, e);\n        }",
        ),
        case(
            "b: folded oracle against a literal",
            &OVER,
            "",
            "        for q in [10, 9] {\n            assert_eq!(over(q) as u32 * 0, 0);\n        }",
        ),
        // (c) an early exit between the literal statements.
        case(
            "c: panic between pins",
            &OVER,
            "",
            "        assert_eq!(over(9), false);\n        panic!(\"x\");\n        #[allow(unreachable_code)]\n        {\n            assert_eq!(over(10), true);\n        }",
        ),
        case(
            "c: unreachable between pins",
            &OVER,
            "",
            "        assert_eq!(over(9), false);\n        unreachable!();\n        #[allow(unreachable_code)]\n        {\n            assert_eq!(over(10), true);\n        }",
        ),
        case(
            "c: Err question mark between pins",
            &OVER,
            "",
            "        assert_eq!(over(9), false);\n        Err::<(), &str>(\"x\")?;\n        #[allow(unreachable_code)]\n        {\n            assert_eq!(over(10), true);\n        }",
        ),
        case(
            "c: process exit between pins",
            &OVER,
            "",
            "        assert_eq!(over(9), false);\n        std::process::exit(0);\n        #[allow(unreachable_code)]\n        {\n            assert_eq!(over(10), true);\n        }",
        ),
        case(
            "c: exiting helper before pins",
            &OVER,
            FINISH,
            "        finish(0);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case_with_top(
            "c: exiting helper in the parent module",
            &OVER,
            FINISH_TOP,
            "",
            "        finish(0);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "c: helper exiting through another helper at top level",
            &OVER,
            CHAINED_EXIT,
            "        outer();\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "c: helper that loops into an exit",
            &OVER,
            LOOP_EXIT,
            "        halt();\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "c: helper whose if and else both exit",
            &OVER,
            BRANCH_EXIT,
            "        halt(10);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "c: helper whose else-if chain exits on every path",
            &OVER,
            ELSE_IF_EXIT,
            "        halt(1);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "c: helper whose match arms all exit",
            &OVER,
            MATCH_EXIT,
            "        halt(7);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "c: closure return before the exit does not leave the helper",
            &OVER,
            CLOSURE_RETURN_BEFORE_EXIT,
            "        halt();\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "c: inner loop break before the exit does not leave the helper",
            &OVER,
            LOOP_EXIT_AFTER_INNER_BREAK,
            "        halt();\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        case(
            "c: expression callee in the assert operand",
            &OVER,
            FINISH,
            "        for (q, e) in [(10, true), (9, false)] {\n            assert_eq!({ (finish)(q); over(q) }, e);\n        }",
        ),
        case(
            "c: exiting call in the failure message",
            &OVER,
            FINISH,
            "        assert_eq!(over(10), true, \"{}\", finish::<>(0));\n        assert_eq!(over(9), false);",
        ),
        // (d) a zero row hides the return-value change.
        case(
            "d: zero row in for table",
            &DBL,
            "",
            "        for (q, e) in [(0, 0)] {\n            assert_eq!(dbl(q), e);\n        }",
        ),
        case(
            "d: zero literal row",
            &DBL,
            "",
            "        for q in [0u32] {\n            assert_eq!(dbl(q), 0)\n        }",
        ),
        case(
            "d: plain zero literal",
            &DBL,
            "",
            "        assert_eq!(dbl(0), 0);",
        ),
        case(
            "b: plain folded literal",
            &OVER,
            "",
            "        assert_eq!(over(10) as u32 * 0, 0);\n        assert_eq!(over(9) as u32 * 0, 0);",
        ),
        case(
            "c: one pin that does not reach the boundary",
            &OVER,
            "",
            "        assert_eq!(over(9), false);",
        ),
        predicate_case(
            "c: conditional boundary pin",
            &OVER,
            "",
            "        assert_eq!(over(9), false);\n        if std::env::args().count() > 100 {\n            assert_eq!(over(10), true);\n        }",
        ),
        // (e) a cast argument whose value is not resolved.
        case(
            "e: cast argument",
            &OVER,
            "",
            "        assert_eq!(over(-1i64 as u32), true);",
        ),
        // (#19606) a word `as` in a string never hides a real cast, and a
        // comment keeps the raw reading.
        case(
            "e: cast beside a string that says as",
            &OVER,
            "",
            "        assert_eq!(over((\"as\", -1i64 as u32).1), true);",
        ),
        case(
            "e: cast after a comment that says as",
            &OVER,
            "",
            "        assert_eq!(over(/* as */ -1i64 as u32), true);",
        ),
        case(
            "e: cast after a comment holding a comma",
            &OVER,
            "",
            "        assert_eq!(over(/* a, as */ -1i64 as u32), true);",
        ),
        case(
            "e: cast of the length of a raw string that says as",
            &OVER,
            "",
            "        assert_eq!(over(r\"a as b\".len() as u32 + 100), true);",
        ),
        case(
            "e: cast hidden behind a comment holding a comma and a quote",
            &OVER,
            "",
            "        assert_eq!(over(/* a, \" */ -1i64 as u32 /* \" */), true);",
        ),
        case(
            "e: cast after a line comment holding a comma and a quote",
            &OVER,
            "",
            "        assert_eq!(\n            over(\n                // a, \"\n                -1i64 as u32 // \"\n            ),\n            true\n        );",
        ),
        // (f) the other operand of `&&` decides the result.
        case(
            "f: short-circuit operand decides",
            &OVER2,
            "",
            "        assert_eq!(over2(10, 10), false);",
        ),
    ]
}

/// Shapes that must keep reading `exposed`, each really telling the two
/// versions apart, on exactly the families the unchanged analysis credits.
fn controls() -> Vec<Case> {
    const BOTH: &[&str] = &["predicate", "return_value"];
    const RETURN_VALUE: &[&str] = &["return_value"];
    vec![
        control(
            "imported value named like a later loop binding",
            &SUM_TO_PRODUCT,
            RETURN_VALUE,
            IMPORTED_X,
            "        {\n            use k::x;\n            assert_eq!(dbl(x), 12);\n        }\n        for x in [2] {}",
        ),
        control(
            "imported value named like an earlier loop binding",
            &SUM_TO_PRODUCT,
            RETURN_VALUE,
            IMPORTED_X,
            "        for x in [2] {}\n        {\n            use k::x;\n            {\n                assert_eq!(dbl(x), 12);\n            }\n        }",
        ),
        control(
            "for table",
            &OVER,
            BOTH,
            "",
            "        for (q, e) in [(10, true), (9, false)] {\n            assert_eq!(over(q), e);\n        }",
        ),
        control(
            "plain literals either side",
            &OVER,
            BOTH,
            "",
            "        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "helper that does not exit before pins",
            &OVER,
            BOTH,
            "    fn note(_: u32) -> bool {\n        true\n    }\n",
            "        note(0);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "non-zero row on dbl",
            &DBL,
            RETURN_VALUE,
            "",
            "        for (q, e) in [(2, 6)] {\n            assert_eq!(dbl(q), e);\n        }",
        ),
        control(
            "short-circuit operand lets the change decide",
            &OVER2,
            RETURN_VALUE,
            "",
            "        assert_eq!(over2(10, 11), true);\n        assert_eq!(over2(9, 11), false);",
        ),
        control(
            "unrelated const in a nested for block",
            &OVER,
            BOTH,
            "",
            "        for (q, e) in [(10, true), (9, false)] {\n            const K: u32 = 1;\n            assert_eq!(over(q), e);\n        }",
        ),
        control(
            "unrelated use in a nested block",
            &OVER,
            BOTH,
            "",
            "        {\n            use std::collections::HashMap;\n            let _map: HashMap<u32, u32> = HashMap::new();\n            assert_eq!(over(10), true);\n            assert_eq!(over(9), false);\n        }",
        ),
        control(
            "owner re-imported by its own path in a nested for block",
            &OVER,
            BOTH,
            "",
            "        for (q, e) in [(10, true), (9, false)] {\n            use super::over;\n            assert_eq!(over(q), e);\n        }",
        ),
        control(
            "mixed zero and non-zero rows on dbl",
            &DBL,
            RETURN_VALUE,
            "",
            "        for (q, e) in [(0, 0), (2, 6)] {\n            assert_eq!(dbl(q), e);\n        }",
        ),
        control(
            "or gate that is false, pins either side",
            &OVER2_OR,
            RETURN_VALUE,
            "",
            "        assert_eq!(over2(10, 5), true);\n        assert_eq!(over2(9, 5), false);",
        ),
        control(
            "resolvable literal cast",
            &OVER,
            &[],
            "",
            "        assert_eq!(over(10u8 as u32), true);\n        assert_eq!(over(9u8 as u32), false);",
        ),
        control(
            "helper whose only exit is on an error branch",
            &OVER,
            BOTH,
            GUARDED_EXIT,
            "        check(0);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "helper with an early return before its exit",
            &OVER,
            BOTH,
            RETURN_BEFORE_EXIT,
            "        halt(10);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "helper with a question mark that always fails before its exit",
            &OVER,
            BOTH,
            TRY_BEFORE_EXIT,
            "        let _ = halt(10);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "helper whose loop breaks before its exit",
            &OVER,
            BOTH,
            BREAK_BEFORE_EXIT,
            "        halt(10);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "helper with only one branch that exits, called on the other",
            &OVER,
            BOTH,
            ONE_BRANCH_EXITS,
            "        halt(1);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "helper with a match arm that returns, called on it",
            &OVER,
            BOTH,
            MATCH_ARM_RETURNS,
            "        halt(5);\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        control(
            "local variable named like an exiting helper",
            &OVER,
            BOTH,
            FINISH,
            "        let finish = 3;\n        let _unused = finish;\n        assert_eq!(over(10), true);\n        assert_eq!(over(9), false);",
        ),
        // (#19606) the confusing element is not what the refusal is for.
        control(
            "string argument that says as",
            &OVER_STR,
            BOTH,
            "",
            "        assert_eq!(over(\"sold as is\"), true);\n        assert_eq!(over(\"sold as i\"), false);",
        ),
    ]
}

fn exposed_families(case: &Case) -> Result<(Vec<&'static str>, bool), String> {
    let build = |owner: &str| {
        if case.integration {
            (
                format!("{owner}{}", case.top),
                Some(integration_source(&case.items, &case.body)),
            )
        } else {
            (source(owner, case.top, &case.items, &case.body), None)
        }
    };
    if std::env::var("RIPR_DEBUG_CASE").is_ok() {
        eprintln!("CASE {}", case.name);
    }
    let (lib, test_file) = build(case.owner.changed);
    let repo = TempRepo::create(&lib, case.owner.diff, test_file.as_deref())?;
    let (predicate, return_value) = repo.classes()?;
    if predicate.is_none() && return_value.is_none() {
        return Err(format!("{}: premise: no finding on line 2", case.name));
    }
    let (wrong, wrong_test_file) = build(case.owner.original);
    let correct_passes = tests_pass(&lib, test_file.as_deref(), case.name)?;
    let wrong_passes = tests_pass(&wrong, wrong_test_file.as_deref(), case.name)?;
    let mut exposed = Vec::new();
    let return_value = return_value.filter(|_| !case.predicate_only);
    for (family, class) in [("predicate", predicate), ("return_value", return_value)] {
        if class == Some(ExposureClass::Exposed) {
            exposed.push(family);
        }
    }
    Ok((exposed, correct_passes != wrong_passes))
}

#[test]
fn literal_rows_that_cannot_tell_the_versions_apart_never_read_exposed() -> Result<(), String> {
    let mut mismatches = Vec::new();
    for case in refusals().into_iter().chain(residual_refusals()) {
        let (exposed, distinguishes) = match exposed_families(&case) {
            Ok(read) => read,
            Err(error) => {
                mismatches.push(format!("{}: {error}", case.name));
                continue;
            }
        };
        assert!(
            !distinguishes,
            "{}: premise: the tests must give the same outcome on both owners",
            case.name
        );
        if !exposed.is_empty() {
            mismatches.push(format!("{}: {exposed:?} read exposed", case.name));
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
    Ok(())
}

#[test]
fn literal_rows_that_tell_the_versions_apart_stay_exposed() -> Result<(), String> {
    let mut mismatches = Vec::new();
    for case in controls().into_iter().chain(residual_controls()) {
        let (exposed, distinguishes) = match exposed_families(&case) {
            Ok(read) => read,
            Err(error) => {
                mismatches.push(format!("{}: {error}", case.name));
                continue;
            }
        };
        assert!(
            distinguishes,
            "{}: premise: the tests must catch the original owner",
            case.name
        );
        if exposed != case.expect {
            mismatches.push(format!(
                "{}: expected exactly {:?} to read exposed, got {exposed:?}",
                case.name, case.expect
            ));
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
    Ok(())
}
