//! #9529: immutable revisions retain explicit inputs or verified action defaults.
//! Resolved via exact upstream heads/tags on 2026-10-22; rust-cache v2 is
//! annotated, so the pin is its peeled commit, not its tag-object SHA.
//! 035fceb3 hard-codes 1.95.0 for both generated 1.95 and 1.95.0 refs and
//! declares no toolchain input; stable/v1 and both taiki variants consume inputs.
//! Build/release jobs use generic v1 with explicit 1.100.0; the CI MSRV job
//! deliberately retains the generated 1.95.0 action and explicit Cargo selector.
//! Only the prebuilt cargo-deny verifier and the stable coverage comparison
//! intentionally retain a floating stable compiler setup.
//!
//! #18470: repo-wide registration point. `compiler_setups_use_the_build_pin_or_a_named_exception`
//! also asserts one literal totals triple `[69, 1, 2]`: 69 owned-build setups
//! (the reviewed build pin above), one source MSRV setup, and two intentional
//! stable controls. That literal is the only place a new workflow's setup is
//! registered repo-wide. Adding a correctly pinned owned-build setup to any
//! workflow (new or existing) must bump the first number in the same commit
//! and register its row in `REGISTERED_PER_FILE_COUNTS`; the totals failure
//! names the file(s) whose count changed, not only the number. See the totals assert
//! in that test and `tools/repo-policy/tests/workflow_contracts/README.md`.
#[path = "../../test_support.rs"]
pub(super) mod test_support;

use std::collections::BTreeMap;

// (workflow, action, original ref, resolved commit, required input, count).
type Pin = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
    usize,
);

const PINS: &[Pin] = &[
    (
        "badge-endpoints.yml",
        "dtolnay/rust-toolchain",
        "v1",
        "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
        Some("toolchain: 1.100.0"),
        1,
    ),
    (
        "ci.yml",
        "Swatinem/rust-cache",
        "v2",
        "d1527c8f67ef9af357290475d4af4b0fab8f12e0",
        None,
        3,
    ),
    (
        "ci.yml",
        "dtolnay/rust-toolchain",
        "v1",
        "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
        Some("toolchain: 1.100.0"),
        2,
    ),
    (
        "ci.yml",
        "dtolnay/rust-toolchain",
        "1.95.0",
        "035fceb3c12fb0c6a9461b52775e16473133e591",
        None,
        1,
    ),
    (
        // #12252: the extension e2e moved out of ci.yml into the reusable workflow.
        "vscode-e2e.yml",
        "dtolnay/rust-toolchain",
        "v1",
        "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
        Some("toolchain: 1.100.0"),
        1,
    ),
    (
        "dx-scoreboard.yml",
        "Swatinem/rust-cache",
        "v2",
        "d1527c8f67ef9af357290475d4af4b0fab8f12e0",
        None,
        1,
    ),
    (
        "dx-scoreboard.yml",
        "dtolnay/rust-toolchain",
        "v1",
        "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
        Some("toolchain: 1.100.0"),
        1,
    ),
    (
        "first-run-archive.yml",
        "dtolnay/rust-toolchain",
        "v1",
        "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
        Some("toolchain: 1.100.0"),
        1,
    ),
    (
        "first-run-install.yml",
        "Swatinem/rust-cache",
        "v2.9.3", // Already pinned by the #9527 owner; retain its composition contract.
        "d1527c8f67ef9af357290475d4af4b0fab8f12e0",
        None,
        1,
    ),
    (
        "first-run-install.yml",
        "dtolnay/rust-toolchain",
        "v1",
        "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
        Some("toolchain: 1.100.0"),
        2,
    ),
    (
        // #18716: this lane previously installed the compiler with a raw
        // rustup run block, invisible to this inventory.
        "focused-tests.yml",
        "dtolnay/rust-toolchain",
        "v1",
        "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
        Some("toolchain: 1.100.0"),
        1,
    ),
    (
        "future-clippy.yml",
        "Swatinem/rust-cache",
        "v2",
        "d1527c8f67ef9af357290475d4af4b0fab8f12e0",
        None,
        1,
    ),
    (
        "future-clippy.yml",
        "dtolnay/rust-toolchain",
        "v1",
        "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
        Some("toolchain: 1.100.0"),
        1,
    ),
    (
        "fuzz.yml",
        "dtolnay/rust-toolchain",
        "v1",
        "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
        Some("toolchain: 1.100.0"),
        1,
    ),
    (
        "goldens-rebless.yml",
        "dtolnay/rust-toolchain",
        "v1",
        "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
        Some("toolchain: 1.100.0"),
        1,
    ),
    (
        "macos-advisory.yml",
        "Swatinem/rust-cache",
        "v2",
        "d1527c8f67ef9af357290475d4af4b0fab8f12e0",
        None,
        1,
    ),
    (
        "macos-advisory.yml",
        "dtolnay/rust-toolchain",
        "v1",
        "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
        Some("toolchain: 1.100.0"),
        2,
    ),
    (
        "mutation-spot-check-python.yml",
        "dtolnay/rust-toolchain",
        "v1",
        "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
        Some("toolchain: 1.100.0"),
        2,
    ),
    (
        "mutation-spot-check-typescript.yml",
        "dtolnay/rust-toolchain",
        "v1",
        "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
        Some("toolchain: 1.100.0"),
        1,
    ),
    (
        "mutation-spot-check.yml",
        "dtolnay/rust-toolchain",
        "v1",
        "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
        Some("toolchain: 1.100.0"),
        2,
    ),
    (
        "outcome-nightly.yml",
        "dtolnay/rust-toolchain",
        "v1",
        "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
        Some("toolchain: 1.100.0"),
        1,
    ),
    (
        "pilot-ranking.yml",
        "Swatinem/rust-cache",
        "v2",
        "d1527c8f67ef9af357290475d4af4b0fab8f12e0",
        None,
        1,
    ),
    (
        "pilot-ranking.yml",
        "dtolnay/rust-toolchain",
        "v1",
        "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
        Some("toolchain: 1.100.0"),
        1,
    ),
    (
        "printed-command-paste.yml",
        "Swatinem/rust-cache",
        "v2",
        "d1527c8f67ef9af357290475d4af4b0fab8f12e0",
        None,
        1,
    ),
    (
        "printed-command-paste.yml",
        "dtolnay/rust-toolchain",
        "v1",
        "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
        Some("toolchain: 1.100.0"),
        1,
    ),
    (
        "public-proof.yml",
        "Swatinem/rust-cache",
        "v2",
        "d1527c8f67ef9af357290475d4af4b0fab8f12e0",
        None,
        1,
    ),
    (
        "public-proof.yml",
        "dtolnay/rust-toolchain",
        "v1",
        "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
        Some("toolchain: 1.100.0"),
        1,
    ),
    (
        "routed-rust.yml",
        "Swatinem/rust-cache",
        "v2",
        "d1527c8f67ef9af357290475d4af4b0fab8f12e0",
        None,
        1, // Only Docs restores the product cache. H builds source policy cold (#17709).
    ),
    (
        "routed-rust.yml",
        "dtolnay/rust-toolchain",
        "v1",
        "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
        Some("toolchain: 1.100.0"),
        3, // Docs gate, qualification-only admission formatting and the H-only policy preflight (#17438).
    ),
    (
        "rust-corpus.yml",
        "Swatinem/rust-cache",
        "v2",
        "d1527c8f67ef9af357290475d4af4b0fab8f12e0",
        None,
        1,
    ),
    (
        "rust-corpus.yml",
        "dtolnay/rust-toolchain",
        "v1",
        "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
        Some("toolchain: 1.100.0"),
        1,
    ),
    (
        "rust-gates.yml",
        "Swatinem/rust-cache",
        "v2",
        "d1527c8f67ef9af357290475d4af4b0fab8f12e0",
        None,
        1,
    ),
    (
        "rust-gates.yml",
        "dtolnay/rust-toolchain",
        "v1",
        "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
        Some("toolchain: 1.100.0"),
        1,
    ),
    (
        "rust-gates.yml",
        "taiki-e/install-action",
        "v2.90.3",
        "cfdb7ed4ccc7c7dce37759eae89dc5674b469b39",
        Some("tool: ${{ inputs.use-scratch && 'sccache,nextest' || 'nextest' }}"),
        1,
    ),
    (
        "security.yml",
        "dtolnay/rust-toolchain",
        "stable",
        "b725eda525362e7cf34af9a7243cac1e3f01a7ec",
        Some("toolchain: stable"),
        1,
    ),
    (
        "security.yml",
        "taiki-e/install-action",
        "v2.90.3",
        "cfdb7ed4ccc7c7dce37759eae89dc5674b469b39",
        Some("tool: cargo-deny@0.20.2"),
        1,
    ),
    (
        "size-scaling.yml",
        "dtolnay/rust-toolchain",
        "v1",
        "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
        Some("toolchain: 1.100.0"),
        2,
    ),
    (
        "source-of-truth.yml",
        "dtolnay/rust-toolchain",
        "v1",
        "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
        Some("toolchain: 1.100.0"),
        2,
    ),
    (
        "windows-advisory.yml",
        "Swatinem/rust-cache",
        "v2",
        "d1527c8f67ef9af357290475d4af4b0fab8f12e0",
        None,
        3,
    ),
    (
        "windows-advisory.yml",
        "dtolnay/rust-toolchain",
        "v1",
        "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
        Some("toolchain: 1.100.0"),
        3,
    ),
    (
        "zed-extension.yml",
        "dtolnay/rust-toolchain",
        "v1",
        "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
        Some("toolchain: 1.100.0"),
        1,
    ),
];

fn source(name: &str) -> Result<String, String> {
    std::fs::read_to_string(
        test_support::workspace_root()?
            .join(".github/workflows")
            .join(name),
    )
    .map_err(|e| e.to_string())
}

/// #18716: a compiler setup installed by a raw rustup run block has no
/// reviewed action revision or step-local input, so the pin contract below
/// cannot see it. These command spellings are the install/select operations
/// that create such a setup; `rustup which` and env selectors only consume a
/// toolchain the pinned action already installed.
const RAW_RUSTUP_SETUP_COMMANDS: [&str; 4] = [
    "rustup toolchain install",
    "rustup default",
    "rustup override",
    "rustup update",
];

fn raw_rustup_setup_commands(text: &str) -> Vec<&'static str> {
    RAW_RUSTUP_SETUP_COMMANDS
        .iter()
        .copied()
        .filter(|command| text.lines().any(|line| line.contains(command)))
        .collect()
}

fn verify(text: &str, pin: &Pin) -> Result<usize, String> {
    let (_, action, original_ref, revision, input, _) = pin;
    let header = format!("uses: {action}@{revision} # {original_ref}");
    let mut count = 0;
    for step in text.split("\n      - ").skip(1) {
        let headers = step
            .lines()
            .enumerate()
            .filter_map(|(index, line)| {
                let key = if index == 0 {
                    Some(line)
                } else {
                    line.strip_prefix("        ")
                }?;
                key.starts_with("uses: ").then_some(key)
            })
            .collect::<Vec<_>>();
        if headers != [header.as_str()] {
            continue;
        }
        count += 1;
        // Upstream's generated 1.95/1.95.0 revision hard-codes 1.95.0 in
        // runs.steps[parse].env; it does not declare inputs.toolchain. A with
        // value would be ignored, so it cannot establish the toolchain claim.
        if *revision == "035fceb3c12fb0c6a9461b52775e16473133e591"
            && step
                .split_once("\n        with:\n")
                .is_some_and(|(_, inputs)| {
                    inputs
                        .lines()
                        .take_while(|line| line.trim().is_empty() || line.starts_with("          "))
                        .any(|line| line.starts_with("          toolchain:"))
                })
        {
            return Err(format!("{header} does not accept a toolchain input"));
        }
        if let Some(input) = input
            && !step
                .split_once("\n        with:\n")
                .is_some_and(|(_, inputs)| {
                    inputs
                        .lines()
                        .take_while(|line| line.trim().is_empty() || line.starts_with("          "))
                        .any(|line| line.strip_prefix("          ") == Some(*input))
                })
        {
            return Err(format!("{header} lost its step-local {input}"));
        }
    }
    Ok(count)
}

#[test]
fn burn_down_pins_preserve_step_local_tool_selections() -> Result<(), String> {
    let mut total = 0;
    for pin in PINS {
        let count = verify(&source(pin.0)?, pin)?;
        assert_eq!(count, pin.5, "{} {}@{}", pin.0, pin.1, pin.2);
        total += count;
    }
    assert_eq!(
        total, 56,
        "56 reviewed action steps retain their explicit selections"
    );
    Ok(())
}

/// #18470 registered per-file `[owned-build, msrv, stable]` compiler-setup
/// counts. This is the diagnostic baseline only (not the `PINS` table): when
/// the repo-wide totals change, the failure names the rows that differ.
const REGISTERED_PER_FILE_COUNTS: &[(&str, [usize; 3])] = &[
    ("badge-endpoints.yml", [1, 0, 0]),
    ("ci.yml", [2, 1, 0]),
    ("completions-smoke.yml", [1, 0, 0]),
    ("coverage.yml", [1, 0, 0]),
    ("dx-scoreboard.yml", [1, 0, 0]),
    ("first-run-archive.yml", [1, 0, 0]),
    ("first-run-install.yml", [2, 0, 0]),
    ("focused-tests.yml", [1, 0, 0]),
    ("future-clippy.yml", [1, 0, 1]),
    ("fuzz.yml", [1, 0, 0]),
    ("goldens-rebless.yml", [1, 0, 0]),
    ("kani.yml", [1, 0, 0]),
    ("linux-nextest-shards.yml", [1, 0, 0]),
    ("macos-advisory.yml", [2, 0, 0]),
    ("mutation-spot-check-python.yml", [2, 0, 0]),
    ("mutation-spot-check-typescript.yml", [1, 0, 0]),
    ("mutation-spot-check.yml", [2, 0, 0]),
    ("npm-launcher.yml", [1, 0, 0]),
    ("outcome-nightly.yml", [1, 0, 0]),
    ("package-family-qualification.yml", [3, 0, 0]),
    ("pilot-measure.yml", [1, 0, 0]),
    ("pilot-ranking.yml", [1, 0, 0]),
    ("printed-command-paste.yml", [1, 0, 0]),
    ("public-proof.yml", [1, 0, 0]),
    ("python-wheel-qualification.yml", [5, 0, 0]),
    ("python-wheelhouse-qualification.yml", [2, 0, 0]),
    ("release-publication.yml", [4, 0, 0]),
    ("routed-rust.yml", [3, 0, 0]),
    ("rust-corpus.yml", [1, 0, 0]),
    ("rust-gates.yml", [1, 0, 0]),
    ("rust-test-shards.yml", [1, 0, 0]),
    ("security.yml", [0, 0, 1]),
    ("server-archive-qualification.yml", [3, 0, 0]),
    ("size-scaling.yml", [2, 0, 0]),
    ("source-of-truth.yml", [2, 0, 0]),
    ("source-only-ci.yml", [1, 1, 0]),
    ("source-only-promotion-composition.yml", [1, 0, 0]),
    ("source-only-security.yml", [0, 0, 1]),
    ("test-analytics.yml", [1, 0, 0]),
    ("vscode-e2e.yml", [1, 0, 0]),
    ("windows-advisory-shards.yml", [4, 0, 0]),
    ("windows-advisory.yml", [3, 0, 0]),
    ("windows-editor-hang-hunt.yml", [1, 0, 0]),
    ("windows-gate.yml", [1, 0, 0]),
    ("windows-packaged-qualification.yml", [1, 0, 0]),
    ("windows-subset-qualification.yml", [1, 0, 0]),
    ("zed-extension.yml", [1, 0, 0]),
];

#[test]
fn compiler_setups_use_the_build_pin_or_a_named_exception() -> Result<(), String> {
    let workflows = test_support::workspace_root()?.join(".github/workflows");
    let mut totals = [0; 3];
    let mut per_file: Vec<(String, [usize; 3])> = Vec::new();
    for entry in std::fs::read_dir(workflows).map_err(|error| error.to_string())? {
        let path = entry.map_err(|error| error.to_string())?.path();
        if !matches!(
            path.extension().and_then(|extension| extension.to_str()),
            Some("yml" | "yaml")
        ) {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("workflow filename must be UTF-8")?;
        let text = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
        // These two existing comment spellings name the same reviewed generic
        // action commit. Keep their configuration while enforcing its input.
        let build_ref = if matches!(name, "coverage.yml" | "test-analytics.yml") {
            "master"
        } else {
            "v1"
        };
        let pins = [
            (
                "",
                "dtolnay/rust-toolchain",
                build_ref,
                "683b588c487a69d01f6c6ddf40f036ff682cc2c8",
                Some("toolchain: 1.100.0"),
                0,
            ),
            (
                "",
                "dtolnay/rust-toolchain",
                "1.95.0",
                "035fceb3c12fb0c6a9461b52775e16473133e591",
                None,
                0,
            ),
            (
                "",
                "dtolnay/rust-toolchain",
                "stable",
                "b725eda525362e7cf34af9a7243cac1e3f01a7ec",
                Some("toolchain: stable"),
                0,
            ),
        ];
        // These later mainline jobs already use another generic revision.
        // Its action.yml consumes inputs.toolchain; retain the revision and
        // require the exact build pin instead of relying on its stable default.
        let later_build_pin = (
            "",
            "dtolnay/rust-toolchain",
            "v1",
            "4cda84d5c5c54efe2404f9d843567869ab1699d4",
            Some("toolchain: 1.100.0"),
            0,
        );
        let counts = [
            verify(&text, &pins[0])? + verify(&text, &later_build_pin)?,
            verify(&text, &pins[1])?,
            verify(&text, &pins[2])?,
        ];
        let declared = text
            .lines()
            .filter(|line| {
                let key = line.trim_start();
                key.strip_prefix("- ")
                    .unwrap_or(key)
                    .starts_with("uses: dtolnay/rust-toolchain@")
            })
            .count();
        assert_eq!(
            counts.iter().sum::<usize>(),
            declared,
            "{name}: compiler setup has an unreviewed revision or missing step-local input"
        );
        assert!(
            raw_rustup_setup_commands(&text).is_empty(),
            "{name}: compiler setup installs a toolchain outside the reviewed pinned action: {:?}",
            raw_rustup_setup_commands(&text)
        );
        let exceptions = [
            (
                1,
                matches!(name, "ci.yml" | "source-only-ci.yml").then_some("msrv"),
            ),
            (
                2,
                match name {
                    "security.yml" | "source-only-security.yml" => Some("cargo-deny"),
                    "future-clippy.yml" => Some("stable-repo-policy"),
                    _ => None,
                },
            ),
        ];
        for (index, job) in exceptions {
            assert_eq!(counts[index], usize::from(job.is_some()), "{name}");
            if let Some(job) = job {
                let pin = &pins[index];
                let header = format!("uses: {}@{} # {}", pin.1, pin.3, pin.2);
                assert!(
                    repo_policy::routed_rust_job_block_any(&text, job, |line| {
                        line.strip_prefix("      - ") == Some(header.as_str())
                            || line.strip_prefix("        ") == Some(header.as_str())
                    }),
                    "{name}: compiler exception must remain in {job}"
                );
            }
        }
        for (total, count) in totals.iter_mut().zip(counts) {
            *total += count;
        }
        if counts != [0, 0, 0] {
            per_file.push((name.to_owned(), counts));
        }
    }
    // #18470: name the workflow(s) behind a count change, not only the number.
    // A new correctly pinned setup registers here: update its per-file row and
    // the totals literal in the same commit as the workflow change.
    let changed: Vec<String> = REGISTERED_PER_FILE_COUNTS
        .iter()
        .filter_map(|(name, expected)| {
            let actual = per_file
                .iter()
                .find(|(file, _)| file == name)
                .map(|(_, counts)| *counts);
            (actual != Some(*expected)).then(|| {
                format!(
                    "{name}: registered {expected:?}, actual {:?}",
                    actual.unwrap_or([0, 0, 0])
                )
            })
        })
        .chain(
            per_file
                .iter()
                .filter(|(file, _)| {
                    !REGISTERED_PER_FILE_COUNTS
                        .iter()
                        .any(|(name, _)| name == file)
                })
                .map(|(file, counts)| format!("{file}: unregistered, actual {counts:?}")),
        )
        .collect();
    assert!(
        totals == [71, 2, 3] && changed.is_empty(),
        "owned-build setup totals changed: expected [71, 2, 3] (71 owned-build setups, two source MSRV, three intentional stable controls), got {totals:?}; workflow file(s) whose setup count changed: {changed:?}; update REGISTERED_PER_FILE_COUNTS and the totals literal in this test in the same commit as the workflow change"
    );
    Ok(())
}

#[test]
fn pin_contract_rejects_raw_rustup_compiler_setup() {
    // #18716 discriminating negative: the pinned action stays invisible to
    // the raw-setup detector, and consumers of an installed toolchain
    // (`rustup which`, env selectors) are not setups.
    let pinned = "      - uses: dtolnay/rust-toolchain@683b588c487a69d01f6c6ddf40f036ff682cc2c8 # v1\n        with:\n          toolchain: 1.100.0\n      - run: rustup which --toolchain 1.100.0 cargo\n";
    assert!(raw_rustup_setup_commands(pinned).is_empty());
    for spelling in [
        "          rustup toolchain install 1.100.0 --profile minimal\n",
        "          rustup default 1.100.0\n",
        "          rustup override set 1.100.0\n",
        "          rustup update 1.100.0\n",
    ] {
        let text = format!("{pinned}      - run: |\n{spelling}");
        assert_eq!(raw_rustup_setup_commands(&text).len(), 1, "{spelling}");
    }
}

#[test]
fn pin_contract_rejects_missing_wrong_or_neighboring_inputs() -> Result<(), String> {
    let pin = PINS
        .iter()
        .find(|pin| pin.0 == "rust-gates.yml" && pin.1 == "dtolnay/rust-toolchain")
        .ok_or("missing toolchain control")?;
    let text = source(pin.0)?;
    assert_eq!(verify(&text, pin)?, 1);
    for wrong in [
        text.replace("          toolchain: 1.100.0\n", ""),
        text.replace("toolchain: 1.100.0", "toolchain: stable"),
        text.replace("          toolchain: 1.100.0\n", "")
            + "\n      - name: unrelated\n        with:\n          toolchain: 1.100.0\n",
    ] {
        assert_ne!(wrong, text, "mutation must change the source");
        assert!(
            verify(&wrong, pin).is_err(),
            "wrong step-local toolchain passed"
        );
    }
    let wrong_revision = text.replace(pin.3, "0000000000000000000000000000000000000000");
    assert_eq!(verify(&wrong_revision, pin)?, 0);

    let routed_pin = PINS
        .iter()
        .find(|pin| pin.0 == "routed-rust.yml" && pin.1 == "dtolnay/rust-toolchain")
        .ok_or("missing routed toolchain control")?;
    let routed = source(routed_pin.0)?;
    let header = format!("uses: {}@{} # {}", routed_pin.1, routed_pin.3, routed_pin.2);
    let steps = routed
        .split("\n      - ")
        .filter(|step| step.lines().any(|line| line.trim() == header))
        .collect::<Vec<_>>();
    assert_eq!(steps.len(), 3);
    for step in steps {
        for replacement in [
            step.replace("          toolchain: 1.100.0", ""),
            step.replace("toolchain: 1.100.0", "toolchain: stable"),
        ] {
            let selected = format!("\n      - {step}\n      - ");
            let changed_step = format!("\n      - {replacement}\n      - ");
            assert_eq!(routed.matches(selected.as_str()).count(), 1);
            let wrong = routed.replacen(selected.as_str(), changed_step.as_str(), 1);
            assert_ne!(wrong, routed, "mutation must change one routed step");
            let expected = format!("{header} lost its step-local toolchain: 1.100.0");
            assert_eq!(verify(&wrong, routed_pin), Err(expected));
        }
    }
    Ok(())
}

#[test]
fn pin_contract_rejects_inputs_in_other_step_mappings() -> Result<(), String> {
    for action in ["dtolnay/rust-toolchain", "taiki-e/install-action"] {
        let pin = PINS
            .iter()
            .find(|pin| pin.1 == action && pin.4.is_some())
            .ok_or("missing input decoy control")?;
        let input = pin.4.ok_or("expected explicit input")?;
        let (key, _) = input.split_once(':').ok_or("expected input key")?;
        for decoy in [
            format!("        env:\n          {input}\n"),
            format!("        env:\n          DECOY: |\n            {input}\n"),
        ] {
            let text = format!(
                "steps:\n      - uses: {}@{} # {}\n        with:\n          {key}: wrong\n{decoy}",
                pin.1, pin.3, pin.2
            );
            assert!(
                verify(&text, pin).is_err(),
                "{action} credited an input outside with: {decoy}"
            );
        }
    }
    Ok(())
}

#[test]
fn pin_contract_rejects_uses_headers_in_step_data() -> Result<(), String> {
    for (file, action, reference) in [
        ("ci.yml", "dtolnay/rust-toolchain", "1.95.0"),
        ("ci.yml", "Swatinem/rust-cache", "v2"),
        ("rust-gates.yml", "taiki-e/install-action", "v2.90.3"),
        ("security.yml", "taiki-e/install-action", "v2.90.3"),
    ] {
        let pin = PINS
            .iter()
            .find(|pin| pin.0 == file && pin.1 == action && pin.2 == reference)
            .ok_or("missing header control")?;
        let header = format!("uses: {}@{} # {}", pin.1, pin.3, pin.2);
        let wrong = format!(
            "uses: {}@0000000000000000000000000000000000000000 # {}",
            pin.1, pin.2
        );
        let input = pin
            .4
            .map(|input| format!("        with:\n          {input}\n"))
            .unwrap_or_default();
        for prefix in [String::new(), "name: control\n        ".to_string()] {
            let text = format!(
                "steps:\n      - {prefix}{wrong}\n{input}        env:\n          DECOY: |\n            {header}\n"
            );
            assert_eq!(
                verify(&text, pin)?,
                0,
                "{action} credited a header in step data"
            );
            let positive = text.replace(&wrong, &header);
            assert_eq!(verify(&positive, pin)?, 1, "normal step header must pass");
            let duplicate = positive.replace(
                "        env:\n",
                &format!("        {header}\n        env:\n"),
            );
            assert_eq!(verify(&duplicate, pin)?, 0, "duplicate header must fail");
        }
    }
    Ok(())
}

#[test]
fn first_run_main_composition_keeps_both_new_actions_pinned() -> Result<(), String> {
    let text = source("first-run-install.yml")?;
    let (_, main_job) = text
        .split_once("\n  first-run-main:\n")
        .ok_or("current-main companion job must exist")?;
    for action in ["dtolnay/rust-toolchain", "Swatinem/rust-cache"] {
        let pin = PINS
            .iter()
            .find(|pin| pin.0 == "first-run-install.yml" && pin.1 == action)
            .ok_or("missing first-run action contract")?;
        assert_eq!(verify(main_job, pin)?, 1);
        let pinned = format!("{}@{} # {}", pin.1, pin.3, pin.2);
        let unpinned = main_job.replace(&pinned, &format!("{}@{}", pin.1, pin.2));
        assert_ne!(unpinned, main_job, "must unpin the real companion step");
        let violations = repo_policy::workflow_unpinned_action_violations(
            ".github/workflows/first-run-install.yml",
            &unpinned,
            &BTreeMap::new(),
        );
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert!(violations[0].contains(action), "{violations:?}");
    }
    Ok(())
}

#[test]
fn fixed_toolchain_revision_rejects_ignored_override_inputs() -> Result<(), String> {
    for reference in ["1.95", "1.95.0"] {
        // The live MSRV job still uses this generated revision. Both upstream
        // version refs resolve to it, even though builds now use generic v1.
        let pin = &(
            "synthetic.yml",
            "dtolnay/rust-toolchain",
            reference,
            "035fceb3c12fb0c6a9461b52775e16473133e591",
            None,
            1,
        );
        assert!(pin.4.is_none(), "fixed revision has no toolchain input");
        let text = format!("steps:\n      - uses: {}@{} # {}\n", pin.1, pin.3, pin.2);
        assert_eq!(verify(&text, pin)?, 1);
        for value in ["1.95", "1.95.0", "stable"] {
            let wrong = format!("{text}        with:\n          toolchain: {value}\n");
            assert!(
                verify(&wrong, pin).is_err(),
                "ignored override was credited"
            );
        }
    }
    Ok(())
}
