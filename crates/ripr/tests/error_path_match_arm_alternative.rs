#![cfg(feature = "lang-rust")]
//! #22314: an `error_path` probe on a match arm must not read `exposed` when
//! the diff only adds a pattern alternative and a later arm would return the
//! same error for that input. The `match_arm` probe on the same line already
//! stays `weakly_exposed`.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "#[derive(Debug, PartialEq)]
pub struct Bad;

#[derive(Debug, PartialEq)]
pub enum U {
    A,
}

impl std::str::FromStr for U {
    type Err = Bad;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            \"b\" | \"c\" => Err(Bad),
            _ => Err(Bad),
        }
    }
}
";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -10,7 +10,7 @@ impl std::str::FromStr for U {
     type Err = Bad;
     fn from_str(s: &str) -> Result<Self, Self::Err> {
         match s {
-            \"b\" => Err(Bad),
+            \"b\" | \"c\" => Err(Bad),
             _ => Err(Bad),
         }
     }
 }
";

fn changed_arm_findings(test_body: &str) -> Result<Vec<(ProbeFamily, ExposureClass)>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root: PathBuf = std::env::temp_dir().join(format!(
        "ripr-error-path-match-alt-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let lib = format!(
        "{OWNER}
#[cfg(test)]
mod tests {{
    use super::*;
    #[test]
    fn pins_c() {{
{test_body}
    }}
}}
"
    );
    let result = (|| -> Result<Vec<(ProbeFamily, ExposureClass)>, String> {
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(root.join("src/lib.rs"), &lib).map_err(|error| error.to_string())?;
        std::fs::write(root.join("diff.patch"), DIFF).map_err(|error| error.to_string())?;
        let output = check_workspace(CheckInput {
            root: root.clone(),
            base: None,
            diff_file: Some(root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let mut rows = Vec::new();
        for finding in &output.findings {
            let on_changed_arm = finding.probe.expression.contains("\"b\" | \"c\"")
                || (finding.probe.family == ProbeFamily::ErrorPath
                    && finding.probe.expression.trim() == "Err(Bad)");
            if on_changed_arm {
                rows.push((finding.probe.family.clone(), finding.class.clone()));
            }
        }
        rows.sort_by(|left, right| format!("{:?}", left.0).cmp(&format!("{:?}", right.0)));
        Ok(rows)
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

fn class_of(
    family: ProbeFamily,
    rows: &[(ProbeFamily, ExposureClass)],
) -> Result<ExposureClass, String> {
    rows.iter()
        .find(|(probe_family, _)| *probe_family == family)
        .map(|(_, class)| class.clone())
        .ok_or_else(|| {
            format!(
                "missing {family:?} finding on the changed arm line; had {:?}",
                rows.iter()
                    .map(|(family, class)| (format!("{family:?}"), format!("{class:?}")))
                    .collect::<Vec<_>>()
            )
        })
}

#[test]
fn coincident_fallback_error_stays_weak() -> Result<(), String> {
    let body = "        assert_eq!(\"c\".parse::<U>(), Err(Bad));";
    let rows = changed_arm_findings(body)?;
    assert_ne!(
        class_of(ProbeFamily::ErrorPath, &rows)?,
        ExposureClass::Exposed,
        "error_path must not read exposed when the fallback returns the same error"
    );
    assert_eq!(
        class_of(ProbeFamily::MatchArm, &rows)?,
        ExposureClass::WeaklyExposed,
        "match_arm on a pattern-only extension stays weakly_exposed"
    );
    Ok(())
}

fn multi_arm_hunk_findings(
    owner_src: &str,
    diff: &str,
    test_body: &str,
) -> Result<Vec<(ProbeFamily, ExposureClass)>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root: PathBuf = std::env::temp_dir().join(format!(
        "ripr-error-path-match-multi-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let lib = format!(
        "{owner_src}
#[cfg(test)]
mod tests {{
    use super::*;
    #[test]
    fn pins_c() {{
{test_body}
    }}
}}
"
    );
    let result = (|| -> Result<Vec<(ProbeFamily, ExposureClass)>, String> {
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(root.join("src/lib.rs"), &lib).map_err(|error| error.to_string())?;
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
        let mut rows = Vec::new();
        for finding in &output.findings {
            let on_changed_arm = finding.probe.expression.contains("\"b\" | \"c\"")
                || (finding.probe.family == ProbeFamily::ErrorPath
                    && finding.probe.expression.trim().starts_with("Err("));
            if on_changed_arm {
                rows.push((finding.probe.family.clone(), finding.class.clone()));
            }
        }
        rows.sort_by(|left, right| format!("{:?}", left.0).cmp(&format!("{:?}", right.0)));
        Ok(rows)
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

#[test]
fn merged_neighbour_arm_keeps_error_path_exposed() -> Result<(), String> {
    const OWNER: &str = "#[derive(Debug, PartialEq)]
pub enum E { Bad, Low }

#[derive(Debug, PartialEq)]
pub enum U { A }

pub fn f(s: &str) -> Result<U, E> {
    match s {
        \"b\" | \"c\" => Err(E::Bad),
        _ => Err(E::Bad),
    }
}
";
    const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -8,8 +8,7 @@ pub enum U { A }
 pub fn f(s: &str) -> Result<U, E> {
     match s {
-        \"b\" => Err(E::Bad),
-        \"c\" => Err(E::Low),
+        \"b\" | \"c\" => Err(E::Bad),
         _ => Err(E::Bad),
     }
 }
";
    let rows = multi_arm_hunk_findings(OWNER, DIFF, "        assert_eq!(f(\"c\"), Err(E::Bad));")?;
    assert_eq!(
        class_of(ProbeFamily::ErrorPath, &rows)?,
        ExposureClass::Exposed,
        "merging a neighbour arm changes the answer for c"
    );
    Ok(())
}

#[test]
fn changed_fallback_keeps_error_path_exposed() -> Result<(), String> {
    const OWNER: &str = "#[derive(Debug, PartialEq)]
pub enum E { Bad, Low }

#[derive(Debug, PartialEq)]
pub enum U { A }

pub fn f(s: &str) -> Result<U, E> {
    match s {
        \"b\" | \"c\" => Err(E::Bad),
        _ => Err(E::Bad),
    }
}
";
    const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -8,8 +8,8 @@ pub enum U { A }
 pub fn f(s: &str) -> Result<U, E> {
     match s {
-        \"b\" => Err(E::Bad),
-        _ => Err(E::Low),
+        \"b\" | \"c\" => Err(E::Bad),
+        _ => Err(E::Bad),
     }
 }
";
    let rows = multi_arm_hunk_findings(
        OWNER,
        DIFF,
        "        assert_eq!(f(\"c\"), Err(E::Bad));",
    )?;
    assert_eq!(
        class_of(ProbeFamily::ErrorPath, &rows)?,
        ExposureClass::Exposed,
        "a co-changing fallback must not weaken error_path"
    );
    Ok(())
}

#[test]
fn changed_middle_arm_keeps_error_path_exposed() -> Result<(), String> {
    const OWNER: &str = "#[derive(Debug, PartialEq)]
pub enum E { Bad, Low }

#[derive(Debug, PartialEq)]
pub enum U { A }

pub fn f(s: &str) -> Result<U, E> {
    match s {
        \"b\" | \"c\" => Err(E::Bad),
        \"d\" => Err(E::Bad),
        _ => Err(E::Bad),
    }
}
";
    const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -8,9 +8,8 @@ pub enum U { A }
 pub fn f(s: &str) -> Result<U, E> {
     match s {
         \"b\" => Err(E::Bad),
-        \"c\" => Err(E::Low),
+        \"b\" | \"c\" => Err(E::Bad),
+        \"d\" => Err(E::Bad),
         _ => Err(E::Bad),
     }
 }
";
    let rows = multi_arm_hunk_findings(OWNER, DIFF, "        assert_eq!(f(\"c\"), Err(E::Bad));")?;
    assert_eq!(
        class_of(ProbeFamily::ErrorPath, &rows)?,
        ExposureClass::Exposed,
        "a co-changing middle arm must not weaken error_path"
    );
    Ok(())
}

#[test]
fn different_fallback_error_reads_exposed() -> Result<(), String> {
    const OWNER_OTHER: &str = "#[derive(Debug, PartialEq)]
pub enum ParseError {
    Bad,
    Other,
}

#[derive(Debug, PartialEq)]
pub enum U {
    A,
}

impl std::str::FromStr for U {
    type Err = ParseError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            \"b\" | \"c\" => Err(ParseError::Bad),
            _ => Err(ParseError::Other),
        }
    }
}
";
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root: PathBuf = std::env::temp_dir().join(format!(
        "ripr-error-path-match-alt-other-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let lib = format!(
        "{OWNER_OTHER}
#[cfg(test)]
mod tests {{
    use super::*;
    #[test]
    fn pins_c() {{
        assert_eq!(\"c\".parse::<U>(), Err(ParseError::Bad));
    }}
}}
"
    );
    let diff = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -13,7 +13,7 @@ impl std::str::FromStr for U {
     type Err = ParseError;
     fn from_str(s: &str) -> Result<Self, Self::Err> {
         match s {
-            \"b\" => Err(ParseError::Bad),
+            \"b\" | \"c\" => Err(ParseError::Bad),
             _ => Err(ParseError::Other),
         }
     }
 }
";
    let result = (|| -> Result<(), String> {
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(root.join("src/lib.rs"), &lib).map_err(|error| error.to_string())?;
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
        let error_path = output
            .findings
            .iter()
            .find(|finding| {
                finding.probe.family == ProbeFamily::ErrorPath
                    && finding.probe.expression.contains("\"b\" | \"c\"")
            })
            .or_else(|| {
                output.findings.iter().find(|finding| {
                    finding.probe.family == ProbeFamily::ErrorPath
                        && finding.probe.expression.trim() == "Err(ParseError::Bad)"
                })
            })
            .ok_or("missing error_path finding")?;
        assert!(
            error_path
                .evidence
                .iter()
                .any(|line| { line.contains("exact error variant") }),
            "assert_eq!(.., Err(ParseError::Bad)) should keep the exact-error oracle when the fallback returns Other"
        );
        assert!(
            matches!(
                error_path.class,
                ExposureClass::Exposed | ExposureClass::WeaklyExposed
            ),
            "error_path must stay credited when the fallback error differs; got {:?}",
            error_path.class
        );
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

#[test]
fn intervening_different_error_arm_restores_exposed() -> Result<(), String> {
    const OWNER: &str = "#[derive(Debug, PartialEq)]
pub enum E {
    Bad,
    Other,
}

#[derive(Debug, PartialEq)]
pub enum U {
    A,
}

impl std::str::FromStr for U {
    type Err = E;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            \"b\" | \"c\" => Err(E::Bad),
            \"c\" | \"d\" => Err(E::Other),
            _ => Err(E::Bad),
        }
    }
}
";
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root: PathBuf = std::env::temp_dir().join(format!(
        "ripr-error-path-match-alt-intervening-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let lib = format!(
        "{OWNER}
#[cfg(test)]
mod tests {{
    use super::*;
    #[test]
    fn pins_c() {{
        assert_eq!(\"c\".parse::<U>(), Err(E::Bad));
    }}
}}
"
    );
    let diff = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -13,7 +13,7 @@ impl std::str::FromStr for U {
     type Err = E;
     fn from_str(s: &str) -> Result<Self, Self::Err> {
         match s {
-            \"b\" => Err(E::Bad),
+            \"b\" | \"c\" => Err(E::Bad),
             \"c\" | \"d\" => Err(E::Other),
             _ => Err(E::Bad),
         }
     }
 }
";
    let result = (|| -> Result<(), String> {
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(root.join("src/lib.rs"), &lib).map_err(|error| error.to_string())?;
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
        let error_path = output
            .findings
            .iter()
            .find(|finding| {
                finding.probe.family == ProbeFamily::ErrorPath
                    && finding.probe.expression.contains("\"b\" | \"c\"")
            })
            .or_else(|| {
                output.findings.iter().find(|finding| {
                    finding.probe.family == ProbeFamily::ErrorPath
                        && finding.probe.expression.trim() == "Err(E::Bad)"
                })
            })
            .ok_or("missing error_path finding")?;
        assert!(
            error_path
                .evidence
                .iter()
                .any(|line| line.contains("exact error variant")),
            "must keep exact-error credit when an intervening arm returns a different error"
        );
        assert_ne!(
            error_path.class,
            ExposureClass::NoStaticPath,
            "routing c through the changed arm changes the result versus the intervening arm"
        );
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}
