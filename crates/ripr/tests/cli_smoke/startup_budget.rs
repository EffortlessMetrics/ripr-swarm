//! Startup cost guard (#12906, cheap deterministic controls).
//!
//! Output size already has per-change byte budgets (`agent_output_budget`,
//! `findings_byte_budget`) and run time has the nightly size-scaling and
//! warm-ab lanes. Nothing watched what `ripr` costs before it does any work: a
//! static initializer, an eager table build or a workspace read added ahead of
//! command dispatch taxes every invocation and passes every functional test.
//!
//! The commands below do no analysis, so their cost is the cost of starting.
//! The numbers come from the process itself: CPU time from its resource-cost
//! receipt (#5213), and the memory it owns when it ends from the
//! `ripr_private_memory` line. Neither grows when the runner is busy, as wall
//! time does, and owned memory does not follow the page cache, as the peak
//! resident set does: most of that is pages of the `ripr` program file, and one
//! unchanged file peaked at 41 to 58 MiB (#21259). Wall time is checked only as
//! the best of several runs against a ceiling hundreds of times the measured
//! value.
//!
//! Measured 2026-12-25 on Linux x86_64, dev profile, from this repository's
//! root: every command owned 4.1 to 4.2 MiB, within 0.1 MiB in every run; CPU
//! time was below one 10 ms clock tick; wall time was about 10 ms.
//!
//! Memory that is allocated and given back before the command ends is not seen.
//!
//! A deliberate startup cost raises a ceiling in the same change and says why.
//! To re-measure, run this module with `--nocapture`; every command prints its
//! `startup-budget` line.
// `workspace_root` and the clock types serve only the Linux-only budget test below.
#[cfg(target_os = "linux")]
use super::workspace_root;
use super::{run_command_with_env, unique_external_workspace};
use std::fs;
#[cfg(target_os = "linux")]
use std::time::{Duration, Instant};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

#[cfg(target_os = "linux")]
const TRACE_ENV: &str = "RIPR_REPO_EXPOSURE_LATENCY_TRACE";
const RECEIPT_PREFIX: &str = "ripr_resource_cost_receipt ";
const MEMORY_PREFIX: &str = "ripr_private_memory ";
/// An inherited harness token would put `token=<value>` ahead of the receipt
/// body. An empty value is not a valid token, so the child keeps the plain
/// receipt shape whatever the parent environment carries.
#[cfg(target_os = "linux")]
const NO_RECEIPT_TOKEN: (&str, &str) = ("RIPR_REPO_EXPOSURE_LATENCY_RECEIPT_TOKEN", "");
const MIB: u64 = 1024 * 1024;

/// Runs per command. Memory is judged on the worst run, CPU time on the sum
/// (a single short run usually lands between clock ticks), wall time on the
/// best run.
#[cfg(target_os = "linux")]
const SAMPLES: usize = 5;

/// CPU time allowed across all [`SAMPLES`] runs of one command. Measured: 0.
const CPU_MS_CEILING: u64 = 100;

/// Less than this is not a plausible running process; it means the reading is
/// broken, and a broken instrument must not pass as a small number.
const OWNED_FLOOR_BYTES: u64 = MIB;

/// Memory one command may own when it ends. Measured: 4.2 MiB, so an added
/// 5 MiB fails.
const OWNED_CEILING_BYTES: u64 = 8 * MIB;

/// Best-of-[`SAMPLES`] wall time. Measured: 5 ms. This catches only a gross
/// regression (a child process, a network wait, a repository walk); the CPU
/// and memory ceilings carry the finer signal.
#[cfg(target_os = "linux")]
const WALL_BEST_CEILING: Duration = Duration::from_secs(2);

/// The commands that do no analysis.
const COMMANDS: &[&[&str]] = &[
    &["--version"],
    &["--help"],
    &["check", "--help"],
    &["capabilities"],
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cost {
    cpu_ms: u64,
    owned_bytes: u64,
}

/// The JSON body of the single line in `stderr` that starts with `prefix`.
fn single_line(stderr: &str, prefix: &str) -> Result<serde_json::Value, String> {
    let mut lines = stderr.lines().filter_map(|line| line.strip_prefix(prefix));
    let body = lines
        .next()
        .ok_or_else(|| format!("no `{prefix}` line on stderr:\n{stderr}"))?;
    if lines.next().is_some() {
        return Err(format!("more than one `{prefix}` line:\n{stderr}"));
    }
    serde_json::from_str(body).map_err(|error| format!("`{prefix}` line is not JSON: {error}"))
}

/// The cost stated on `stderr`. Fails when a line is missing or repeated, or
/// when either number is reported unavailable: a measurement that was not
/// taken is never read as zero.
fn cost_from_stderr(stderr: &str) -> Result<Cost, String> {
    let observed = |line: &serde_json::Value, field: &str| -> Result<serde_json::Value, String> {
        let value = &line[field];
        if value["state"] == "observed" {
            Ok(value.clone())
        } else {
            Err(format!("`{field}` was not observed: {line}"))
        }
    };
    let number = |value: &serde_json::Value, key: &str| -> Result<u64, String> {
        value[key]
            .as_u64()
            .ok_or_else(|| format!("no unsigned `{key}`: {value}"))
    };
    let cpu = observed(&single_line(stderr, RECEIPT_PREFIX)?, "cpu")?;
    let owned = observed(
        &single_line(stderr, MEMORY_PREFIX)?,
        "private_anonymous_bytes",
    )?;
    Ok(Cost {
        cpu_ms: number(&cpu, "user_ms")?
            .checked_add(number(&cpu, "system_ms")?)
            .ok_or("CPU time overflows")?,
        owned_bytes: number(&owned, "value")?,
    })
}

/// The verdict for one command's samples. The only place a ceiling is applied.
fn judge(label: &str, samples: &[Cost]) -> Result<(), String> {
    let owned = || samples.iter().map(|cost| cost.owned_bytes);
    let (Some(least), Some(most)) = (owned().min(), owned().max()) else {
        return Err(format!("{label}: no startup measurement was taken"));
    };
    if least < OWNED_FLOOR_BYTES {
        return Err(format!(
            "{label}: {least} owned bytes is below the {OWNED_FLOOR_BYTES}-byte floor; the \
             reading is not measuring this process"
        ));
    }
    if most > OWNED_CEILING_BYTES {
        return Err(format!(
            "{label}: startup memory grew to {most} bytes, over its {OWNED_CEILING_BYTES}-byte \
             budget"
        ));
    }
    let cpu_ms: u64 = samples.iter().map(|cost| cost.cpu_ms).sum();
    if cpu_ms > CPU_MS_CEILING {
        return Err(format!(
            "{label}: startup CPU time grew to {cpu_ms} ms across {} runs, over its \
             {CPU_MS_CEILING} ms budget",
            samples.len()
        ));
    }
    Ok(())
}

// The memory reading exists on Linux only.
#[cfg(target_os = "linux")]
#[test]
fn startup_commands_stay_inside_their_cpu_and_memory_budgets() -> TestResult {
    // An instrumented coverage build maps its counters at load, which is not
    // the cost a user pays. Say so instead of judging it.
    if std::env::var_os("LLVM_PROFILE_FILE").is_some() {
        eprintln!("startup-budget: not judged, this is a coverage-instrumented run");
        return Ok(());
    }
    // This repository is the working directory on purpose: a startup path
    // that begins to read the workspace then pays for a large real one.
    let root = workspace_root();
    for args in COMMANDS {
        let label = args.join(" ");
        let mut samples = Vec::with_capacity(SAMPLES);
        let mut best_wall = Duration::MAX;
        for _ in 0..SAMPLES {
            let started = Instant::now();
            let output = run_command_with_env(
                env!("CARGO_BIN_EXE_ripr"),
                &root,
                args,
                &[(TRACE_ENV, "1"), NO_RECEIPT_TOKEN],
            )?;
            best_wall = best_wall.min(started.elapsed());
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "ripr {label}: {stderr}");
            samples.push(cost_from_stderr(&stderr)?);
        }
        let owned = samples.iter().map(|cost| cost.owned_bytes).max();
        let cpu_ms: u64 = samples.iter().map(|cost| cost.cpu_ms).sum();
        eprintln!(
            "startup-budget {label}: owns {owned:?} bytes (ceiling {OWNED_CEILING_BYTES}), \
             cpu {cpu_ms} ms over {SAMPLES} runs (ceiling {CPU_MS_CEILING} ms), \
             best wall {best_wall:?} (ceiling {WALL_BEST_CEILING:?})"
        );
        judge(&label, &samples)?;
        assert!(
            best_wall <= WALL_BEST_CEILING,
            "ripr {label}: the fastest of {SAMPLES} starts took {best_wall:?}, over \
             {WALL_BEST_CEILING:?}"
        );
    }
    Ok(())
}

fn trace(cpu: &str, owned: &str) -> String {
    format!(
        "noise\n{RECEIPT_PREFIX}{{\"cpu\":{cpu}}}\n{MEMORY_PREFIX}{{\"private_anonymous_bytes\":{owned}}}\n"
    )
}

const OBSERVED_CPU: &str = r#"{"state":"observed","user_ms":10,"system_ms":20}"#;
const OBSERVED_MEMORY: &str = r#"{"state":"observed","value":4300800}"#;
const UNAVAILABLE: &str = r#"{"state":"unavailable","reason":"platform_not_supported"}"#;

#[test]
fn startup_receipt_reader_refuses_missing_repeated_and_unavailable_measurements() -> TestResult {
    let read = cost_from_stderr(&trace(OBSERVED_CPU, OBSERVED_MEMORY))?;
    assert_eq!(
        read,
        Cost {
            cpu_ms: 30,
            owned_bytes: 4_300_800
        }
    );

    let refusals = [
        (
            "no lines",
            "ripr 0.0.0\n".to_string(),
            "no `ripr_resource_cost_receipt",
        ),
        (
            "no memory line",
            format!("{RECEIPT_PREFIX}{{\"cpu\":{OBSERVED_CPU}}}\n"),
            "no `ripr_private_memory",
        ),
        (
            "two receipts",
            trace(OBSERVED_CPU, OBSERVED_MEMORY).repeat(2),
            "more than one",
        ),
        (
            "unavailable cpu",
            trace(UNAVAILABLE, OBSERVED_MEMORY),
            "`cpu` was not observed",
        ),
        (
            "unavailable memory",
            trace(OBSERVED_CPU, UNAVAILABLE),
            "`private_anonymous_bytes` was not observed",
        ),
        (
            "memory without a value",
            trace(OBSERVED_CPU, r#"{"state":"observed"}"#),
            "no unsigned `value`",
        ),
        (
            "not JSON",
            format!("{RECEIPT_PREFIX}{{\n"),
            "line is not JSON",
        ),
    ];
    for (case, stderr, expected) in refusals {
        match cost_from_stderr(&stderr) {
            Ok(cost) => return Err(format!("{case}: read as {cost:?}").into()),
            Err(reason) => assert!(reason.contains(expected), "{case}: {reason}"),
        }
    }
    Ok(())
}

#[test]
fn startup_judge_fails_each_exceeded_budget_and_an_absent_measurement() -> TestResult {
    let cost = |cpu_ms, owned_bytes| Cost {
        cpu_ms,
        owned_bytes,
    };
    let usual = 4_300_800;
    let verdict = |samples: &[Cost]| judge("subject", samples);

    assert_eq!(verdict(&[cost(0, usual), cost(10, usual)]), Ok(()));
    // Exactly at each ceiling passes; one step over fails.
    assert_eq!(
        verdict(&[cost(CPU_MS_CEILING, OWNED_CEILING_BYTES)]),
        Ok(())
    );

    let failures: [(&[Cost], &str); 5] = [
        (&[], "no startup measurement"),
        (
            &[cost(0, usual), cost(0, usual + 5 * MIB)],
            "startup memory grew",
        ),
        (&[cost(0, OWNED_CEILING_BYTES + 1)], "startup memory grew"),
        // No single run is over, the sum is: a cost between clock ticks adds up.
        (
            &[
                cost(CPU_MS_CEILING / 2, usual),
                cost(CPU_MS_CEILING / 2 + 10, usual),
            ],
            "CPU time grew",
        ),
        (
            &[cost(0, usual), cost(0, OWNED_FLOOR_BYTES - 1)],
            "not measuring this process",
        ),
    ];
    for (samples, expected) in failures {
        match verdict(samples) {
            Ok(()) => return Err(format!("{samples:?} passed, expected `{expected}`").into()),
            Err(reason) => assert!(reason.contains(expected), "{samples:?}: {reason}"),
        }
    }
    Ok(())
}

/// Starting must not depend on the directory it starts in. An unparsable
/// `ripr.toml` and manifest make a workspace read ahead of dispatch visible as
/// a failure or as changed output, on every platform and with no timing. A
/// read whose result and errors are both discarded changes neither and is not
/// seen here; only the Linux cost ceilings above can notice that one.
#[test]
fn startup_commands_do_not_read_the_working_directory() -> TestResult {
    let scratch = unique_external_workspace("startup-budget-cwd")?;
    let _cleanup = super::DeclaredHunkScratch(scratch.clone());
    let empty = scratch.join("empty");
    let hostile = scratch.join("hostile");
    fs::create_dir_all(&empty)?;
    fs::create_dir_all(hostile.join("src"))?;
    fs::write(hostile.join("ripr.toml"), "[languages\nenabled = = \n")?;
    fs::write(hostile.join("Cargo.toml"), "[package\nname = \n")?;
    fs::write(hostile.join("src/lib.rs"), "pub fn (((\n")?;

    // A parent that already traces makes every child print its own pid and
    // memory; those lines are the instrument, not the command's output.
    let without_receipts = |stderr: &[u8]| -> String {
        String::from_utf8_lossy(stderr)
            .lines()
            .filter(|line| !line.starts_with(RECEIPT_PREFIX) && !line.starts_with(MEMORY_PREFIX))
            .collect::<Vec<_>>()
            .join("\n")
    };
    for args in COMMANDS {
        let label = args.join(" ");
        let run = |cwd| run_command_with_env(env!("CARGO_BIN_EXE_ripr"), cwd, args, &[]);
        let clean = run(&empty)?;
        let exposed = run(&hostile)?;
        assert!(
            clean.status.success() && exposed.status.success(),
            "ripr {label}: clean {:?}, hostile directory {:?}: {}",
            clean.status,
            exposed.status,
            String::from_utf8_lossy(&exposed.stderr)
        );
        assert!(!clean.stdout.is_empty(), "ripr {label} printed nothing");
        assert_eq!(
            String::from_utf8_lossy(&exposed.stdout),
            String::from_utf8_lossy(&clean.stdout),
            "ripr {label}: stdout depends on the working directory"
        );
        assert_eq!(
            without_receipts(&exposed.stderr),
            without_receipts(&clean.stderr),
            "ripr {label}: stderr depends on the working directory"
        );
    }
    Ok(())
}
