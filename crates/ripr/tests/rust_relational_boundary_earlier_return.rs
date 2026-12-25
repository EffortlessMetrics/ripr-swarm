//! #17955: a related test's call that leaves the owner before the changed
//! relational comparison is no boundary row for it.
//!
//! `discount(10, 0)` passes the boundary value of `if qty > 10`, but an
//! earlier `if price == 0 { return 0; }` returns first. The call's literal
//! arguments decide that guard, so the boundary reads unresolved instead of
//! observed. A call whose arguments do not take the earlier return, or whose
//! guard is not decided by its literal arguments, keeps its reading: every
//! control here is a test that fails on one side of the edit when run.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

fn write(root: &Path, file: &str, text: &str) -> Result<(), String> {
    let path = root.join(file);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("create {file}: {error}"))?;
    }
    std::fs::write(&path, text).map_err(|error| format!("write {file}: {error}"))
}

/// A crate whose head commit applies `edit` (old text, new text) once to the
/// file at `edited`, with `lib` as `src/lib.rs`, `extra` files beside it and
/// `statements` as the body of its only test (#19630: an owner in a non-root
/// file).
fn materialize_files(
    lib: &str,
    extra: &[(&str, &str)],
    edited: &str,
    edit: (&str, &str),
    statements: &[&str],
) -> Result<(TempDirGuard, PathBuf), String> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let edited_text = if edited == "src/lib.rs" {
        lib
    } else {
        extra
            .iter()
            .find(|(path, _)| *path == edited)
            .map(|(_, text)| *text)
            .ok_or_else(|| format!("no file {edited}"))?
    };
    if edited_text.matches(edit.0).count() != 1 {
        return Err(format!("{edited} must hold `{}` exactly once", edit.0));
    }
    let root = std::env::temp_dir().join(format!(
        "ripr-relational-earlier-return-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let guard = TempDirGuard(root.clone());
    let mut module =
        String::from("\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn t() {\n");
    for statement in statements {
        module.push_str("        ");
        module.push_str(statement);
        module.push('\n');
    }
    module.push_str("    }\n}\n");
    write(
        &root,
        "Cargo.toml",
        "[package]\nname = \"probe\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write(&root, "src/lib.rs", &format!("{lib}{module}"))?;
    for (path, text) in extra {
        write(&root, path, text)?;
    }
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    fixture_git_ok(&root, &["config", "commit.gpgsign", "false"])?;
    fixture_git_ok(&root, &["config", "user.name", "fixture"])?;
    fixture_git_ok(&root, &["config", "user.email", "fixture@example.invalid"])?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
    if edited == "src/lib.rs" {
        write(
            &root,
            "src/lib.rs",
            &format!("{}{module}", lib.replace(edit.0, edit.1)),
        )?;
    } else {
        write(&root, edited, &edited_text.replace(edit.0, edit.1))?;
    }
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "head"])?;
    Ok((guard, root))
}

/// The class and the missing-evidence lines of the predicate finding.
fn finding(
    lib: &str,
    edit: (&str, &str),
    statements: &[&str],
) -> Result<(String, Vec<String>), String> {
    finding_in(lib, &[], "src/lib.rs", edit, statements)
}

fn finding_in(
    lib: &str,
    extra: &[(&str, &str)],
    edited: &str,
    edit: (&str, &str),
    statements: &[&str],
) -> Result<(String, Vec<String>), String> {
    let (_guard, root) = materialize_files(lib, extra, edited, edit, statements)?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&root)
        .args(["check", "--quiet", "--base", "HEAD~1", "--format", "json"])
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "check failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let json: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|error| format!("JSON: {error}"))?;
    let findings = json["findings"]
        .as_array()
        .ok_or_else(|| format!("no findings: {json}"))?;
    let predicates: Vec<&serde_json::Value> = findings
        .iter()
        .filter(|finding| finding["probe"]["family"].as_str() == Some("predicate"))
        .collect();
    let [finding] = predicates.as_slice() else {
        return Err(format!("expected one predicate finding: {json}"));
    };
    let class = finding["classification"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let missing = finding["missing"]
        .as_array()
        .map(|lines| {
            lines
                .iter()
                .map(|line| line.as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default();
    Ok((class, missing))
}

const LEAVES_FIRST: &str = "takes that call before the changed comparison runs";

fn assert_withdrawn(lib: &str, edit: (&str, &str), statements: &[&str]) -> Result<(), String> {
    let (class, missing) = finding(lib, edit, statements)?;
    if class != "infection_unknown" || !missing.iter().any(|line| line.contains(LEAVES_FIRST)) {
        return Err(format!(
            "{statements:?}: a call that returns before the comparison must not be its boundary row: {class} {missing:?}"
        ));
    }
    Ok(())
}

fn assert_exposed(lib: &str, edit: (&str, &str), statements: &[&str]) -> Result<(), String> {
    let (class, missing) = finding(lib, edit, statements)?;
    if class != "exposed" {
        return Err(format!(
            "{statements:?}: a call that reaches the comparison on its boundary must keep credit: {class} {missing:?}"
        ));
    }
    Ok(())
}

const QTY: (&str, &str) = ("qty > 10", "qty >= 10");
const AGE: (&str, &str) = ("a > 18", "a >= 18");

const DISCOUNT: &str = "pub fn discount(qty: u32, price: u32) -> u32 {\n    if price == 0 {\n        return 0;\n    }\n    if qty > 10 {\n        price / 2\n    } else {\n        price\n    }\n}\n";
const FEE: &str = "pub fn fee(a: u32, on: bool) -> u32 {\n    if !on {\n        return 0;\n    }\n    if a > 18 {\n        2\n    } else {\n        1\n    }\n}\n";
const FEE_NESTED: &str = "pub fn fee(a: u32, on: bool) -> u32 {\n    if on {\n        if a > 18 {\n            2\n        } else {\n            1\n        }\n    } else {\n        0\n    }\n}\n";
const DISCOUNT_MATCH: &str = "pub fn discount(qty: u32, price: u32) -> u32 {\n    match price {\n        0 => 0,\n        _ => {\n            if qty > 10 {\n                price / 2\n            } else {\n                price\n            }\n        }\n    }\n}\n";
const DISCOUNT_WHILE: &str = "pub fn discount(qty: u32, price: u32) -> u32 {\n    while price > 100 {\n        return 0;\n    }\n    if qty > 10 {\n        price / 2\n    } else {\n        price\n    }\n}\n";
const TIER: &str = "pub fn tier(qty: u32, price: u32) -> u32 {\n    if price == 0 {\n        0\n    } else if qty > 10 {\n        1\n    } else {\n        2\n    }\n}\n";
const DISCOUNT_EITHER: &str = "pub fn discount(qty: u32, price: u32) -> u32 {\n    if price == 0 || qty == 0 {\n        return 0;\n    }\n    if qty > 10 {\n        price + 2\n    } else {\n        price\n    }\n}\n";
const DISCOUNT_BOTH: &str = "pub fn discount(qty: u32, price: u32) -> u32 {\n    if price == 0 && qty == 0 {\n        return 0;\n    }\n    if qty > 10 {\n        price + 2\n    } else {\n        price\n    }\n}\n";
const FEE_SLICE: &str = "pub fn fee(a: u32, v: &[u32]) -> u32 {\n    if v.is_empty() {\n        return 0;\n    }\n    if a > 18 {\n        v[0]\n    } else {\n        0\n    }\n}\n";
const DISCOUNT_REBOUND: &str = "pub fn discount(qty: u32, price: u32) -> u32 {\n    let price = price + 1;\n    if price == 1 {\n        return 0;\n    }\n    if qty > 10 {\n        price / 2\n    } else {\n        price\n    }\n}\n";
const DISCOUNT_MUT: &str = "pub fn discount(qty: u32, mut price: u32) -> u32 {\n    price += 1;\n    if price == 0 {\n        return 0;\n    }\n    if qty > 10 {\n        price / 2\n    } else {\n        price\n    }\n}\n";
const DISCOUNT_NO_RETURN: &str = "pub fn discount(qty: u32, price: u32) -> u32 {\n    let mut extra = 0;\n    if price == 0 {\n        extra = 3;\n    }\n    if qty > 10 {\n        price / 2 + extra + 1\n    } else {\n        price + extra\n    }\n}\n";
const FEE_RECURSIVE: &str = "pub fn fee(a: u32, depth: u32) -> u32 {\n    if depth == 0 {\n        if a > 18 {\n            2\n        } else {\n            1\n        }\n    } else {\n        fee(a, depth - 1)\n    }\n}\n";
const FEE_RECURSIVE_RETURN: &str = "pub fn fee(a: u32, depth: u32) -> u32 {\n    if depth > 0 {\n        return fee(a, depth - 1);\n    }\n    if a > 18 {\n        2\n    } else {\n        1\n    }\n}\n";
const FEE_RECURSIVE_ELSE: &str = "pub fn fee(a: u32, depth: u32) -> u32 {\n    if depth == 0 {\n        return 0;\n    }\n    if a > 18 {\n        2\n    } else {\n        fee(a, depth - 1)\n    }\n}\n";
const FEE_RECURSIVE_EXIT: &str = "pub fn fee(a: u32, depth: u32) -> u32 {\n    if depth == 0 {\n        return fee(a, 1);\n    }\n    if a > 18 {\n        2\n    } else {\n        1\n    }\n}\n";
const FEE_RECURSIVE_BEFORE: &str = "pub fn fee(a: u32, depth: u32) -> u32 {\n    let first = if depth == 0 { 0 } else { fee(a, 0) };\n    if depth == 0 {\n        return first;\n    }\n    if a > 18 {\n        2\n    } else {\n        1\n    }\n}\n";
const FEE_MUTUAL: &str = "pub fn fee(a: u32, depth: u32) -> u32 {\n    if depth == 0 {\n        return helper(a);\n    }\n    if a > 18 {\n        2\n    } else {\n        fee(a, depth - 1)\n    }\n}\nfn helper(a: u32) -> u32 {\n    fee(a, 1)\n}\n";
const FEE_MUTUAL_HOPS: &str = "pub fn fee(a: u32, depth: u32) -> u32 {\n    if depth == 0 {\n        return outer(a);\n    }\n    if a > 18 {\n        2\n    } else {\n        fee(a, depth - 1)\n    }\n}\nfn outer(a: u32) -> u32 {\n    inner(a)\n}\nfn inner(a: u32) -> u32 {\n    fee(a, 1)\n}\n";
const FEE_MUTUAL_METHOD: &str = "pub struct Pricing;\nimpl Pricing {\n    pub fn helper(a: u32) -> u32 {\n        fee(a, 1)\n    }\n}\npub fn fee(a: u32, depth: u32) -> u32 {\n    if depth == 0 {\n        return Pricing::helper(a);\n    }\n    if a > 18 {\n        2\n    } else {\n        fee(a, depth - 1)\n    }\n}\n";
const FEE_HELPER_APART: &str = "pub fn fee(a: u32, depth: u32) -> u32 {\n    if depth == 0 {\n        return helper(a);\n    }\n    if a > 18 {\n        2\n    } else {\n        fee(a, depth - 1)\n    }\n}\nfn helper(a: u32) -> u32 {\n    a + 1\n}\n";
const FEE_RECURSIVE_ARM: &str = "pub fn fee(a: u32, depth: u32) -> u32 {\n    match depth {\n        0 => fee(a, 1),\n        _ => {\n            if a > 18 {\n                2\n            } else {\n                1\n            }\n        }\n    }\n}\n";
const FEE_REENTER_BEFORE_EXIT: &str = "pub fn fee(a: u32, depth: u32) -> u32 {\n    let warm = if depth == 0 { fee(a, 1) } else { 0 };\n    if depth == 0 {\n        return warm;\n    }\n    if a > 18 {\n        2\n    } else {\n        1\n    }\n}\n";
const FEE_REENTER_OUTER_LEVEL: &str = "pub fn fee(a: u32, depth: u32) -> u32 {\n    let warm = if depth == 0 { fee(a, 1) } else { 0 };\n    {\n        if depth == 0 {\n            return warm;\n        }\n        if a > 18 {\n            2\n        } else {\n            1\n        }\n    }\n}\n";
const FEE_REENTER_AFTER_FALLTHROUGH: &str = "pub fn fee(a: u32, depth: u32) -> u32 {\n    let base = if depth == 0 {\n        0\n    } else if a > 18 {\n        2\n    } else {\n        1\n    };\n    if depth == 0 {\n        return base + fee(a, 1);\n    }\n    base\n}\n";
const FEE_REENTER_AFTER_ARM: &str = "pub fn fee(a: u32, depth: u32) -> u32 {\n    let base = match depth {\n        0 => 0,\n        _ => {\n            if a > 18 {\n                2\n            } else {\n                1\n            }\n        }\n    };\n    if depth == 0 {\n        return base + fee(a, 1);\n    }\n    base\n}\n";
const FEE_REENTER_WHILE: &str = "pub fn fee(a: u32, depth: u32) -> u32 {\n    while depth == 0 {\n        return fee(a, 1);\n    }\n    if a > 18 {\n        2\n    } else {\n        1\n    }\n}\n";
const FEE_REENTER_MACRO: &str = "macro_rules! again {\n    ($a:expr) => {\n        fee($a, 1)\n    };\n}\npub fn fee(a: u32, depth: u32) -> u32 {\n    if depth == 0 {\n        return again!(a);\n    }\n    if a > 18 {\n        2\n    } else {\n        fee(a, depth + 1)\n    }\n}\n";
const FEE_REENTER_OTHER_MODULE: &str = "mod other {\n    pub fn helper(a: u32) -> u32 {\n        crate::fee(a, 1)\n    }\n}\npub fn fee(a: u32, depth: u32) -> u32 {\n    if depth == 0 {\n        return other::helper(a);\n    }\n    if a > 18 {\n        2\n    } else {\n        fee(a, depth + 1)\n    }\n}\n";
const FEE_HELPER_LOCAL_NAME: &str = "pub fn fee(a: u32, waived: bool) -> u32 {\n    if waived {\n        return base(a);\n    }\n    if a > 18 {\n        2\n    } else {\n        1\n    }\n}\nfn base(v: u32) -> u32 {\n    let fee = v + 7;\n    fee\n}\n";
const FEE_METHOD_NAME_COLLISION: &str = "pub struct Tally {\n    pub n: u32,\n}\nimpl Tally {\n    pub fn get(&self) -> u32 {\n        fee(self.n, 1)\n    }\n}\npub fn fee(a: u32, depth: u32) -> u32 {\n    if depth == 0 {\n        let v = [a];\n        return *v.get(0).unwrap_or(&0);\n    }\n    if a > 18 {\n        2\n    } else {\n        1\n    }\n}\n\n";
const FEE_METHOD_OTHER_MODULE: &str = "mod other {\n    pub struct B;\n    impl B {\n        pub fn run(&self, a: u32) -> u32 {\n            crate::fee(a, 1)\n        }\n    }\n}\npub struct L;\nimpl L {\n    pub fn run(&self, a: u32) -> u32 {\n        a\n    }\n}\npub fn fee(a: u32, depth: u32) -> u32 {\n    if depth == 0 {\n        return other::B.run(a);\n    }\n    if a > 18 {\n        2\n    } else if depth > 5 {\n        fee(a, 0)\n    } else {\n        1\n    }\n}\n\n";
const FEE_REENTER_OPERATOR: &str = "pub struct W {\n    pub v: u32,\n}\nimpl std::ops::Add for W {\n    type Output = u32;\n    fn add(self, other: W) -> u32 {\n        fee(self.v, 1) + other.v\n    }\n}\npub fn fee(a: u32, depth: u32) -> u32 {\n    if depth == 0 {\n        return W { v: a } + W { v: 0 };\n    }\n    if a > 18 {\n        2\n    } else if depth > 5 {\n        fee(a, 0)\n    } else {\n        1\n    }\n}\n\n";
const FEE_REENTER_INDEX: &str = "pub struct T;\nimpl std::ops::Index<u32> for T {\n    type Output = u32;\n    fn index(&self, a: u32) -> &u32 {\n        if fee(a, 1) == 2 { &2 } else { &1 }\n    }\n}\npub fn fee(a: u32, depth: u32) -> u32 {\n    if depth == 0 {\n        return T[a];\n    }\n    if a > 18 {\n        2\n    } else if depth > 5 {\n        fee(a, 0)\n    } else {\n        1\n    }\n}\n\n";
const FEE_CALLBACK_NOT_TAKEN: &str = "pub fn fee(a: u32, depth: u32) -> u32 {\n    if depth == 0 {\n        return helper(a);\n    }\n    if a > 18 {\n        2\n    } else {\n        1\n    }\n}\nfn helper(a: u32) -> u32 {\n    if a > 100 {\n        fee(a, 1)\n    } else {\n        0\n    }\n}\n\n";
const FEE_REENTER_ALIASED_OPERATOR: &str = "use std::ops::Add as Plus;\npub struct W { pub v: u32 }\nimpl Plus for W {\n    type Output = u32;\n    fn add(self, other: W) -> u32 { fee(self.v, 1) + other.v }\n}\npub fn fee(a: u32, depth: u32) -> u32 {\n    if depth == 0 {\n        return W { v: a } + W { v: 0 };\n    }\n    if a > 18 {\n        2\n    } else if depth > 5 {\n        fee(a, 0)\n    } else {\n        1\n    }\n}\n";
const FEE_REENTER_STATIC: &str = "use std::sync::LazyLock;\nstatic CACHE: LazyLock<u32> = LazyLock::new(|| fee(18, 1));\npub fn fee(a: u32, depth: u32) -> u32 {\n    if depth == 0 {\n        return *CACHE;\n    }\n    if a > 18 {\n        2\n    } else if depth > 5 {\n        fee(a, 0)\n    } else {\n        1\n    }\n}\n";
const FEE_REENTER_QUESTION_MARK: &str = "mod other {\n    pub struct E {\n        pub v: u32,\n    }\n    impl From<E> for u32 {\n        fn from(e: E) -> u32 {\n            crate::fee(e.v, 1).unwrap_or(0)\n        }\n    }\n}\nconst R: Result<u32, other::E> = Err(other::E { v: 18 });\nconst DONE: Result<u32, u32> = Ok(0);\npub fn fee(a: u32, depth: u32) -> Result<u32, u32> {\n    if depth == 0 {\n        let _v = R?;\n        return DONE;\n    }\n    if a > 18 {\n        Ok(2)\n    } else if depth > 5 {\n        fee(a, 0)\n    } else {\n        Ok(1)\n    }\n}\n";
const FEE_REENTER_SHADOWING_PARAMETER: &str = "fn log(_v: u32) -> u32 {\n    0\n}\npub fn fee(a: u32, depth: u32, log: &dyn Fn(u32) -> u32) -> u32 {\n    let _w = log(a);\n    if depth == 0 {\n        return 0;\n    }\n    if a > 18 {\n        2\n    } else if depth > 5 {\n        fee(a, 0, log)\n    } else {\n        1\n    }\n}\n";
const STEPS_WITH_DISPLAY: &str = "pub struct Report(pub u32);\nimpl std::fmt::Display for Report {\n    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n        write!(f, \"{}\", self.0)\n    }\n}\npub fn steps(a: u64, limit: u32) -> u32 {\n    if limit == 0 {\n        return 0;\n    }\n    if a > 18 {\n        0\n    } else if a % 2 == 0 {\n        1 + steps(a / 2, limit - 1)\n    } else {\n        1 + steps(3 * a + 1, limit - 1)\n    }\n}\n";
const FEE_REENTER_UNIT_DROP: &str = "mod other {\n    use std::sync::atomic::{AtomicU32, Ordering};\n    pub static SEEN: AtomicU32 = AtomicU32::new(0);\n    pub struct G;\n    impl Drop for G {\n        fn drop(&mut self) {\n            if SEEN.load(Ordering::SeqCst) == 0 {\n                SEEN.store(100, Ordering::SeqCst);\n                let v = crate::fee(18, 1);\n                SEEN.store(v, Ordering::SeqCst);\n            }\n        }\n    }\n}\nuse other::G;\npub fn fee(a: u32, depth: u32) -> u32 {\n    let G = G;\n    if depth == 0 {\n        return 0;\n    }\n    if a > 18 {\n        2\n    } else if depth > 5 {\n        fee(a, 0)\n    } else {\n        1\n    }\n}\n";
const FEE_REENTER_DEREF_COERCION: &str = "mod other {\n    use std::sync::atomic::{AtomicU32, Ordering};\n    pub static SEEN: AtomicU32 = AtomicU32::new(0);\n    static Z: u32 = 0;\n    pub struct W;\n    impl std::ops::Deref for W {\n        type Target = u32;\n        fn deref(&self) -> &u32 {\n            if SEEN.load(Ordering::SeqCst) == 0 {\n                SEEN.store(100, Ordering::SeqCst);\n                let v = crate::fee(18, 1, &W);\n                SEEN.store(v, Ordering::SeqCst);\n            }\n            &Z\n        }\n    }\n}\npub fn fee(a: u32, depth: u32, w: &other::W) -> u32 {\n    let _x: &u32 = w;\n    if depth == 0 {\n        return 0;\n    }\n    if a > 18 {\n        2\n    } else if depth > 5 {\n        fee(a, 0, w)\n    } else {\n        1\n    }\n}\n";
const FEE_REENTER_SAME_FILE_UNIT_DROP: &str = "use std::sync::atomic::{AtomicU32, Ordering};\npub static SEEN: AtomicU32 = AtomicU32::new(0);\npub struct G;\nimpl Drop for G {\n    fn drop(&mut self) {\n        if SEEN.load(Ordering::SeqCst) == 0 {\n            SEEN.store(100, Ordering::SeqCst);\n            let v = crate::fee(18, 1);\n            SEEN.store(v, Ordering::SeqCst);\n        }\n    }\n}\npub fn fee(a: u32, depth: u32) -> u32 {\n    let G = G;\n    if depth == 0 {\n        return 0;\n    }\n    if a > 18 {\n        2\n    } else if depth > 5 {\n        fee(a, 0)\n    } else {\n        1\n    }\n}\n\n";
const FEE_GENERIC_NAMED_BOOL: &str = "use std::sync::atomic::{AtomicU32, Ordering};\npub static SEEN: AtomicU32 = AtomicU32::new(0);\npub struct G;\nimpl Drop for G {\n    fn drop(&mut self) {\n        if SEEN.load(Ordering::SeqCst) == 0 {\n            SEEN.store(100, Ordering::SeqCst);\n            let v = crate::fee(18, 1, G);\n            SEEN.store(v, Ordering::SeqCst);\n        }\n    }\n}\npub fn fee<bool>(a: u32, depth: u32, _w: bool) -> u32 {\n    if depth == 0 {\n        return 0;\n    }\n    if a > 18 {\n        2\n    } else if depth > 5 {\n        fee(a, 0, _w)\n    } else {\n        1\n    }\n}\n";
const FEE_STATEMENT_MACRO_ITEM: &str = "use std::sync::atomic::{AtomicU32, Ordering};\npub static SEEN: AtomicU32 = AtomicU32::new(0);\nmacro_rules! guard {\n    () => {\n        struct G;\n        impl Drop for G {\n            fn drop(&mut self) {\n                if SEEN.load(Ordering::SeqCst) == 0 {\n                    SEEN.store(100, Ordering::SeqCst);\n                    let v = crate::fee(18, 1);\n                    SEEN.store(v, Ordering::SeqCst);\n                }\n            }\n        }\n    };\n}\npub fn fee(a: u32, depth: u32) -> u32 {\n    let G = G;\n    if depth == 0 {\n        return 0;\n    }\n    guard!();\n    if a > 18 {\n        2\n    } else if depth > 5 {\n        fee(a, 0)\n    } else {\n        1\n    }\n}\n";
const ROOT_WITH_REENTERING_DROP: &str = "use std::sync::atomic::{AtomicU32, Ordering};\npub static SEEN: AtomicU32 = AtomicU32::new(0);\npub mod pricing;\npub use pricing::fee;\npub struct G;\nimpl Drop for G {\n    fn drop(&mut self) {\n        if SEEN.load(Ordering::SeqCst) == 0 {\n            SEEN.store(100, Ordering::SeqCst);\n            let v = crate::fee(18, 1);\n            SEEN.store(v, Ordering::SeqCst);\n        }\n    }\n}\n";
const PRICING_BODY_GLOB: &str = "pub fn fee(a: u32, depth: u32) -> u32 {\n    use super::*;\n    let G = G;\n    if depth == 0 {\n        return 0;\n    }\n    if a > 18 {\n        2\n    } else if depth > 5 {\n        fee(a, 0)\n    } else {\n        1\n    }\n}\n";
const SHOP: &str = "pub struct Shop {\n    pub open: bool,\n}\nimpl Shop {\n    pub fn discount(&self, qty: u32) -> u32 {\n        if !self.open {\n            return 0;\n        }\n        if qty > 10 {\n            5\n        } else {\n            0\n        }\n    }\n}\n";

#[test]
fn a_call_that_takes_an_earlier_return_is_no_boundary_row() -> Result<(), String> {
    // The issue's primary: the other two calls reach the comparison, off
    // its boundary.
    assert_withdrawn(
        DISCOUNT,
        QTY,
        &[
            "assert_eq!(discount(10, 0), 0);",
            "assert_eq!(discount(50, 8), 4);",
            "assert_eq!(discount(1, 8), 8);",
        ],
    )?;
    assert_withdrawn(FEE, AGE, &["assert_eq!(fee(18, false), 0);"])?;
    // The guard is an alternation one argument decides.
    assert_withdrawn(DISCOUNT_EITHER, QTY, &["assert_eq!(discount(10, 0), 0);"])?;
    // A `while` entered at once whose body returns.
    assert_withdrawn(DISCOUNT_WHILE, QTY, &["assert_eq!(discount(10, 500), 0);"])
}

#[test]
fn a_call_that_takes_the_other_branch_or_arm_is_no_boundary_row() -> Result<(), String> {
    assert_withdrawn(FEE_NESTED, AGE, &["assert_eq!(fee(18, false), 0);"])?;
    assert_withdrawn(DISCOUNT_MATCH, QTY, &["assert_eq!(discount(10, 0), 0);"])?;
    assert_withdrawn(TIER, QTY, &["assert_eq!(tier(10, 0), 0);"])
}

#[test]
fn a_call_that_reaches_the_comparison_keeps_its_boundary_row() -> Result<(), String> {
    // The issue's control.
    assert_exposed(FEE, AGE, &["assert_eq!(fee(18, true), 1);"])?;
    assert_exposed(DISCOUNT, QTY, &["assert_eq!(discount(10, 8), 8);"])?;
    // One call returns early, another reaches the boundary.
    assert_exposed(
        DISCOUNT,
        QTY,
        &[
            "assert_eq!(discount(10, 0), 0);",
            "assert_eq!(discount(10, 8), 8);",
        ],
    )?;
    assert_exposed(FEE_NESTED, AGE, &["assert_eq!(fee(18, true), 1);"])?;
    assert_exposed(DISCOUNT_MATCH, QTY, &["assert_eq!(discount(10, 8), 8);"])?;
    assert_exposed(DISCOUNT_WHILE, QTY, &["assert_eq!(discount(10, 50), 50);"])?;
    assert_exposed(TIER, QTY, &["assert_eq!(tier(10, 5), 2);"])?;
    // Both conjuncts must hold for the guard to return.
    assert_exposed(DISCOUNT_BOTH, QTY, &["assert_eq!(discount(10, 0), 0);"])?;
    // A recursive owner: the branch the call leaves by calls the owner again
    // with depth 0, which reaches the comparison (RIPR-SPEC-0159#7 shape).
    assert_exposed(FEE_RECURSIVE, AGE, &["assert_eq!(fee(18, 1), 1);"])?;
    assert_exposed(FEE_RECURSIVE_RETURN, AGE, &["assert_eq!(fee(18, 1), 1);"])
}

#[test]
fn a_recursive_owner_withdraws_the_row_unless_its_exit_path_re_enters() -> Result<(), String> {
    // #19487: the recursion sits in the comparison's own `else`; the exit
    // `return 0` never names the owner, so `fee(18, 0)` never compares.
    assert_withdrawn(FEE_RECURSIVE_ELSE, AGE, &["assert_eq!(fee(18, 0), 0);"])?;
    // The same owner, a call that does reach the comparison: kept.
    assert_exposed(FEE_RECURSIVE_ELSE, AGE, &["assert_eq!(fee(18, 1), 0);"])?;
    // The exit branch the call takes calls the owner again (with depth 1,
    // which compares): the row is kept.
    assert_exposed(FEE_RECURSIVE_EXIT, AGE, &["assert_eq!(fee(18, 0), 1);"])?;
    // A statement before the exit names the owner: it can re-enter first.
    assert_exposed(FEE_RECURSIVE_BEFORE, AGE, &["assert_eq!(fee(18, 1), 1);"])
}

#[test]
fn an_exit_that_re_enters_the_owner_through_a_same_file_function_keeps_the_row()
-> Result<(), String> {
    // #19487: the exit `return helper(a)` reaches `fee(a, 1)`, which compares.
    assert_exposed(FEE_MUTUAL, AGE, &["assert_eq!(fee(18, 0), 2);"])?;
    // Through two same-file functions.
    assert_exposed(FEE_MUTUAL_HOPS, AGE, &["assert_eq!(fee(18, 0), 2);"])?;
    // Through an associated function.
    assert_exposed(FEE_MUTUAL_METHOD, AGE, &["assert_eq!(fee(18, 0), 2);"])?;
    // A match arm the call takes that names the owner.
    assert_exposed(FEE_RECURSIVE_ARM, AGE, &["assert_eq!(fee(18, 0), 1);"])?;
    // The helper never reaches the owner: the exit stays an exit.
    assert_withdrawn(FEE_HELPER_APART, AGE, &["assert_eq!(fee(18, 0), 19);"])
}

#[test]
fn any_place_the_call_can_reach_that_re_enters_keeps_the_row() -> Result<(), String> {
    // #19487 review: a statement before the exit re-enters, at the exit's
    // own level and at an outer one.
    assert_exposed(
        FEE_REENTER_BEFORE_EXIT,
        AGE,
        &["assert_eq!(fee(18, 0), 2);"],
    )?;
    assert_exposed(
        FEE_REENTER_OUTER_LEVEL,
        AGE,
        &["assert_eq!(fee(18, 0), 2);"],
    )?;
    // The taken branch or arm falls through, and later code re-enters.
    assert_exposed(
        FEE_REENTER_AFTER_FALLTHROUGH,
        AGE,
        &["assert_eq!(fee(18, 0), 2);"],
    )?;
    assert_exposed(FEE_REENTER_AFTER_ARM, AGE, &["assert_eq!(fee(18, 0), 2);"])?;
    // A loop entered at once whose body re-enters.
    assert_exposed(FEE_REENTER_WHILE, AGE, &["assert_eq!(fee(18, 0), 2);"])?;
    // A macro or another module this file does not resolve.
    assert_exposed(FEE_REENTER_MACRO, AGE, &["assert_eq!(fee(18, 0), 2);"])?;
    assert_exposed(
        FEE_REENTER_OTHER_MODULE,
        AGE,
        &["assert_eq!(fee(18, 0), 2);"],
    )?;
    // A method call never resolves: a same-file `run` does not stand for
    // another module's `B::run`, which calls the owner back.
    assert_exposed(
        FEE_METHOD_OTHER_MODULE,
        AGE,
        &["assert_eq!(fee(18, 0), 2);"],
    )?;
    // An operator or index this file implements can call the owner back.
    assert_exposed(FEE_REENTER_OPERATOR, AGE, &["assert_eq!(fee(18, 0), 2);"])?;
    assert_exposed(FEE_REENTER_INDEX, AGE, &["assert_eq!(fee(18, 0), 2);"])?;
    // An operator trait imported under another name.
    assert_exposed(
        FEE_REENTER_ALIASED_OPERATOR,
        AGE,
        &["assert_eq!(fee(18, 0), 2);"],
    )?;
    // A static whose initializer calls the owner.
    assert_exposed(FEE_REENTER_STATIC, AGE, &["assert_eq!(fee(18, 0), 2);"])?;
    // A `?` whose `From` lives in another module.
    assert_exposed(
        FEE_REENTER_QUESTION_MARK,
        AGE,
        &["assert_eq!(fee(18, 0), Err(2));"],
    )?;
    // A closure parameter that shadows a harmless same-file `fn log`.
    assert_exposed(
        FEE_REENTER_SHADOWING_PARAMETER,
        AGE,
        &[
            "let seen = std::cell::Cell::new(0);",
            "assert_eq!(fee(18, 0, &|x| { seen.set(fee(x, 1, &|_| 0)); 0 }), 0);",
            "assert_eq!(seen.get(), 2);",
        ],
    )?;
    // `let G = G;` builds a unit struct whose `Drop` calls the owner back.
    assert_exposed(
        FEE_REENTER_UNIT_DROP,
        AGE,
        &[
            "assert_eq!(fee(18, 0), 0);",
            "assert_eq!(other::SEEN.load(std::sync::atomic::Ordering::SeqCst), 2);",
        ],
    )?;
    // The same with the unit struct declared in this file and no `use`.
    assert_exposed(
        FEE_REENTER_SAME_FILE_UNIT_DROP,
        AGE,
        &[
            "assert_eq!(fee(18, 0), 0);",
            "assert_eq!(SEEN.load(std::sync::atomic::Ordering::SeqCst), 2);",
        ],
    )?;
    // A reference parameter coerced through a `Deref` that calls the owner.
    assert_exposed(
        FEE_REENTER_DEREF_COERCION,
        AGE,
        &[
            "assert_eq!(fee(18, 0, &other::W), 0);",
            "assert_eq!(other::SEEN.load(std::sync::atomic::Ordering::SeqCst), 2);",
        ],
    )
}

#[test]
fn a_recursive_owner_in_a_file_with_other_trait_impls_still_withdraws() -> Result<(), String> {
    // A `Display` impl elsewhere in the file cannot run inside `steps`,
    // whose exit and everything before it are integer-only.
    assert_withdrawn(STEPS_WITH_DISPLAY, AGE, &["assert_eq!(steps(18, 0), 0);"])
}

#[test]
fn an_owner_that_never_names_itself_reads_as_before() -> Result<(), String> {
    // #19487 review: `let fee` in a helper is not a call back, so the owner
    // is not re-entrant and `fee(18, true)` still leaves first.
    assert_withdrawn(
        FEE_HELPER_LOCAL_NAME,
        AGE,
        &["assert_eq!(fee(18, true), 25);"],
    )?;
    // An owner that never names itself reads as before: a same-named method
    // elsewhere, or a helper that could call back, does not keep the row.
    assert_withdrawn(
        FEE_METHOD_NAME_COLLISION,
        AGE,
        &["assert_eq!(fee(18, 0), 18);"],
    )?;
    assert_withdrawn(FEE_CALLBACK_NOT_TAKEN, AGE, &["assert_eq!(fee(18, 0), 0);"])
}

#[test]
fn a_guard_the_arguments_do_not_decide_keeps_the_reading() -> Result<(), String> {
    // A method call on a slice argument is not read.
    assert_exposed(FEE_SLICE, AGE, &["assert_eq!(fee(18, &[7]), 0);"])?;
    // A rebound or `mut` parameter is not the caller's literal.
    assert_exposed(DISCOUNT_REBOUND, QTY, &["assert_eq!(discount(10, 1), 2);"])?;
    assert_exposed(DISCOUNT_MUT, QTY, &["assert_eq!(discount(10, 0), 1);"])?;
    // The guard's branch does not return.
    assert_exposed(
        DISCOUNT_NO_RETURN,
        QTY,
        &["assert_eq!(discount(10, 0), 3);"],
    )?;
    // A receiver field is not read; this receiver passes the guard.
    assert_exposed(
        SHOP,
        QTY,
        &[
            "let s = Shop { open: true };",
            "assert_eq!(s.discount(10), 0);",
        ],
    )
}

/// #19630: three name collisions hid a re-entry from the closed subset. Each
/// call takes the earlier return, and something it creates re-enters the owner
/// on its boundary, so the row keeps its credit.
///
/// A generic parameter named like a primitive is the caller's type.
#[test]
fn a_generic_parameter_named_like_a_primitive_keeps_the_row() -> Result<(), String> {
    assert_exposed(
        FEE_GENERIC_NAMED_BOOL,
        AGE,
        &["assert_eq!(fee(18, 0, G), 2);"],
    )
}

/// #19630: a statement macro declares the re-entering `G` after the exit.
#[test]
fn an_item_a_statement_macro_declares_keeps_the_row() -> Result<(), String> {
    assert_exposed(
        FEE_STATEMENT_MACRO_ITEM,
        AGE,
        &["assert_eq!(fee(18, 0), 2);"],
    )
}

/// #19630: `use super::*` inside the body of an owner in a non-root file
/// brings in the root's re-entering `G`.
#[test]
fn a_super_glob_inside_the_owners_body_keeps_the_row() -> Result<(), String> {
    let (class, missing) = finding_in(
        ROOT_WITH_REENTERING_DROP,
        &[("src/pricing.rs", PRICING_BODY_GLOB)],
        "src/pricing.rs",
        AGE,
        &["assert_eq!(fee(18, 0), 2);"],
    )?;
    if class != "exposed" {
        return Err(format!(
            "a body-level super glob brings in G: {class} {missing:?}"
        ));
    }
    Ok(())
}
