//! #6900: a crate's own binding of a trusted non-returning macro name that
//! the owner body invokes (`vec!`) may expand to a `return`, a second source
//! of the pinned value. The owner-side return-path gate refuses the pin then.
//! A binding scoped to another function stays harmless. Each row compiles
//! and runs the same test against the correct and a deliberately wrong
//! library.

use super::{Scratch, compiles, run};
use ripr::{CheckInput, ExposureClass, Mode, ProbeFamily, check_workspace};
use std::ffi::OsStr;
use std::path::PathBuf;

const OWNER: &str = "pub fn owner(x: u32) -> u32 {\n    let _ = vec![0u8];\n    3 * x\n}\n";
const SHADOW: &str =
    "macro_rules! vec {\n    ($($ignored:tt)*) => {\n        return 6\n    };\n}\n";
const EXPORTED_SHADOW: &str = "#[macro_export]\nmacro_rules! vec {\n    ($($ignored:tt)*) => {\n        return 6\n    };\n}\n";
const SCOPED_ELSEWHERE: &str = "pub fn other() -> u32 {\n    macro_rules! vec {\n        ($($ignored:tt)*) => {\n            return 1\n        };\n    }\n    vec![]\n}\n";
const TESTS: &str = "#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn pin() {\n        assert_eq!(owner(2), 6);\n    }\n}\n";

struct Row {
    case: &'static str,
    /// Items written before the owner in `src/lib.rs`.
    before: String,
    /// Items written after the owner in `src/lib.rs`.
    after: &'static str,
    /// Other files under `src/`.
    files: &'static [(&'static str, &'static str)],
    /// Workspace members beside the owner's package, with their files
    /// (paths relative to the workspace root).
    members: &'static [(&'static str, &'static [(&'static str, &'static str)])],
    /// Whether the static check reads the return value `exposed`; the wrong
    /// library fails the test exactly when it does.
    exposed: bool,
}

#[test]
fn a_shadowed_owner_macro_leaves_the_return_pin_unconfirmed() -> Result<(), String> {
    let rows = [
        Row {
            case: "standard_vec",
            before: String::new(),
            after: "",
            files: &[],
            members: &[],
            exposed: true,
        },
        Row {
            case: "same_file_shadow",
            before: SHADOW.to_string(),
            after: "",
            files: &[],
            members: &[],
            exposed: false,
        },
        Row {
            case: "macro_use_module_shadow",
            before: "#[macro_use]\nmod macros;\n".to_string(),
            after: "",
            files: &[("macros.rs", SHADOW)],
            members: &[],
            exposed: false,
        },
        Row {
            case: "shadow_scoped_to_another_function",
            before: String::new(),
            after: SCOPED_ELSEWHERE,
            files: &[],
            members: &[],
            exposed: true,
        },
        // Another workspace crate exports a shadow the owner's crate never
        // imports, so the owner's `vec!` is the standard one and the pin
        // keeps its credit. (A diff run may not index the sibling crate, so
        // this row guards the outcome, not the crate-root comparison.)
        Row {
            case: "shadow_in_another_workspace_crate",
            before: String::new(),
            after: "",
            files: &[],
            members: &[(
                "helper",
                &[
                    (
                        "helper/Cargo.toml",
                        "[package]\nname = \"helper\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
                    ),
                    ("helper/src/lib.rs", EXPORTED_SHADOW),
                ],
            )],
            exposed: true,
        },
    ];
    let rustc = std::env::var_os("RUSTC")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("rustc"));
    for row in rows {
        let case = row.case;
        let scratch = Scratch::create()?;
        let src = scratch.0.join("src");
        std::fs::create_dir(&src).map_err(|e| e.to_string())?;
        let members: Vec<String> = row
            .members
            .iter()
            .map(|(name, _)| format!("\"{name}\""))
            .collect();
        std::fs::write(
            scratch.0.join("Cargo.toml"),
            format!(
                "[package]\nname = \"shadowed_owner_macro\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\nmembers = [{}]\n",
                members.join(", ")
            ),
        )
        .map_err(|e| e.to_string())?;
        for (relative, text) in row.members.iter().flat_map(|(_, files)| files.iter()) {
            let path = scratch.0.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(path, text).map_err(|e| e.to_string())?;
        }
        for (relative, text) in row.files {
            std::fs::write(src.join(relative), text).map_err(|e| e.to_string())?;
        }
        let library =
            |production: &str| format!("{}{}{}{TESTS}", row.before, production, row.after);
        let wrong_owner = OWNER.replacen("    3 * x", "    4 * x", 1);
        let lib = src.join("lib.rs");
        std::fs::write(&lib, library(OWNER)).map_err(|e| e.to_string())?;
        let changed_line = library(OWNER)
            .lines()
            .position(|line| line == "    3 * x")
            .ok_or("missing changed line")?
            + 1;
        let diff = scratch.0.join("diff.patch");
        std::fs::write(
            &diff,
            format!(
                "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{changed_line},1 +{changed_line},1 @@\n-    4 * x\n+    3 * x\n"
            ),
        )
        .map_err(|e| e.to_string())?;
        let report = check_workspace(CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(diff),
            mode: Mode::Fast,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let selected: Vec<_> = report
            .findings
            .iter()
            .filter(|finding| {
                finding.probe.family == ProbeFamily::ReturnValue
                    && finding.probe.location.line == changed_line
            })
            .collect();
        assert_eq!(selected.len(), 1, "{case}: one return-value subject");
        for finding in &selected {
            assert_eq!(
                finding.class == ExposureClass::Exposed,
                row.exposed,
                "{case}: {finding:?}"
            );
        }
        for (label, production, passes) in [
            ("correct", OWNER.to_string(), true),
            ("wrong", wrong_owner.clone(), !row.exposed),
        ] {
            std::fs::write(&lib, library(&production)).map_err(|e| e.to_string())?;
            let executable = scratch
                .0
                .join(format!("{label}{}", std::env::consts::EXE_SUFFIX));
            compiles(
                run(
                    &rustc,
                    &[
                        OsStr::new("--edition=2024"),
                        OsStr::new("--test"),
                        lib.as_os_str(),
                        OsStr::new("-o"),
                        executable.as_os_str(),
                    ],
                )?,
                &format!("{case}/{label}"),
            )?;
            let result = run(&executable, &[OsStr::new("--nocapture")])?;
            assert!(
                String::from_utf8_lossy(&result.stdout).contains("running 1 test"),
                "{case}/{label}: the test must execute"
            );
            assert_eq!(
                result.status.success(),
                passes,
                "{case}/{label}: {}",
                String::from_utf8_lossy(&result.stdout)
            );
        }
    }
    Ok(())
}
