#[test]
fn panic_boundary_reports_and_exits_with_code_two() -> Result<(), String> {
    if std::env::var_os("RIPR_PANIC_HOOK_CHILD").is_some() {
        super::run_startup(|| {
            let trigger = std::env::var("RIPR_PANIC_HOOK_CHILD").unwrap_or_default();
            // Repository text in a panic message, formatted with Display
            // (not Debug) so the raw characters reach the hook.
            assert!(
                trigger != "hostile",
                "{}",
                "hostile\u{1b}[2Jmessage\u{202e}rtl"
            );
            assert_eq!(trigger, "trigger", "panic hook regression");
            Ok(())
        });
        return Err("panic boundary returned instead of exiting".to_owned());
    }

    let executable = std::env::current_exe().map_err(|err| err.to_string())?;
    for (backtrace, closed_stderr) in [("0", false), ("1", false), ("0", true), ("1", true)] {
        let mut command = std::process::Command::new(&executable);
        command
            .args([
                "--exact",
                "tests::panic_boundary_reports_and_exits_with_code_two",
                "--nocapture",
            ])
            .env("RIPR_PANIC_HOOK_CHILD", "1")
            .env("RUST_BACKTRACE", backtrace);
        if closed_stderr {
            let (reader, writer) = std::io::pipe().map_err(|err| err.to_string())?;
            drop(reader);
            command.stderr(writer);
        }
        let output = command
            .output()
            .map_err(|err| format!("failed to run panic-hook child: {err}"))?;
        if output.status.code() != Some(2) {
            return Err(format!(
                "panic-hook child exited with {:?}; stderr: {}",
                output.status.code(),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        if closed_stderr {
            continue;
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !stderr.contains("ripr: internal error (this is a bug):")
            || !stderr.contains("panic hook regression")
        {
            return Err(format!(
                "panic-hook child omitted the formatted report; stderr: {stderr}"
            ));
        }
        // Readable stderr must notice if the captured-backtrace line or the
        // uncaptured recovery note is removed; prefix+payload still pass (#7870).
        let expected_diagnostic = if backtrace == "1" {
            "stack backtrace:"
        } else {
            "note: set RUST_BACKTRACE=1"
        };
        if !stderr.contains(expected_diagnostic) {
            return Err(format!(
                "panic-hook child omitted `{expected_diagnostic}` for RUST_BACKTRACE={backtrace}; stderr: {stderr}"
            ));
        }
    }

    let output = std::process::Command::new(&executable)
        .args([
            "--exact",
            "tests::panic_boundary_reports_and_exits_with_code_two",
            "--nocapture",
        ])
        .env("RIPR_PANIC_HOOK_CHILD", "hostile")
        .env("RUST_BACKTRACE", "0")
        .output()
        .map_err(|err| format!("failed to run hostile panic-hook child: {err}"))?;
    if output.status.code() != Some(2) {
        return Err(format!(
            "hostile panic-hook child exited with {:?}",
            output.status.code()
        ));
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    if stderr.contains('\u{1b}') || stderr.contains('\u{202e}') {
        return Err(format!("panic hook printed raw control text: {stderr:?}"));
    }
    if !stderr.contains("hostile\\u{1b}[2Jmessage\\u{202e}rtl") {
        return Err(format!("panic hook omitted the escaped message: {stderr}"));
    }

    let hostile = super::format_panic_report("a\u{1b}[2Jb\u{202e}c", None);
    let safe = super::terminal_safe_report(hostile);
    if safe.contains('\u{1b}') || safe.contains('\u{202e}') || !safe.contains("a\\u{1b}[2Jb") {
        return Err(format!("panic report kept raw control text: {safe:?}"));
    }

    let report = super::format_panic_report("panic hook regression", Some(("src/main.rs", 42)));
    if report != "ripr: internal error (this is a bug): panic hook regression at src/main.rs:42" {
        return Err(format!("unexpected formatted report: {report}"));
    }
    if !super::is_closed_stdout_panic("failed printing to stdout: Broken pipe (os error 32)")
        || !super::is_closed_stdout_panic(
            "failed printing to stdout: The pipe is being closed. (os error 232)",
        )
        || !super::is_closed_stdout_panic(
            "failed printing to stdout: The pipe has been ended. (os error 109)",
        )
        || super::is_closed_stdout_panic("failed printing to stdout: Permission denied")
        || super::is_closed_stdout_panic("Broken pipe")
    {
        return Err("closed-stdout detection must match only EPIPE on stdout".to_owned());
    }
    let full = super::stdout_write_failure_report(
        "failed printing to stdout: No space left on device (os error 28)",
    );
    if full.as_deref()
        != Some(
            "ripr: write to stdout failed: No space left on device (os error 28); check where ripr's output goes (a full disk, a closed or read-only file) and rerun; the output is incomplete",
        )
        || super::stdout_write_failure_report("index out of bounds").is_some()
    {
        return Err(format!("stdout write failure report regressed: {full:?}"));
    }
    if !super::is_closed_stdout_error("write to stdout failed: Broken pipe (os error 32)")
        || !super::is_closed_stdout_error(
            "write repo exposure JSON failed: Broken pipe (os error 32)",
        )
        || !super::is_closed_stdout_error(
            "flush stdout failed: The pipe is being closed. (os error 232)",
        )
        || super::is_closed_stdout_error("write to stdout failed: Permission denied")
        || super::is_closed_stdout_error("git stdin write failed: Broken pipe (os error 32)")
    {
        return Err("closed-stdout error detection must match only stdout EPIPE".to_owned());
    }
    if super::exit_code() != 2 {
        return Err(format!("unexpected exit code: {}", super::exit_code()));
    }
    Ok(())
}

/// One 16 KiB buffer per frame, used by reference so each frame needs at
/// least one copy. At opt-level 0 (profile.test) a frame may hold up to three
/// copies (init, black_box argument, black_box result), so the real cost is
/// 16-48 KiB per frame.
fn consume_stack(frames: usize) -> usize {
    let mut block = [0_u8; 16 * 1024];
    block[frames % block.len()] = 1;
    let block = std::hint::black_box(&block);
    if frames == 0 {
        usize::from(block[0])
    } else {
        consume_stack(frames - 1) + usize::from(block[frames % block.len()])
    }
}

/// #19665: the commands run on a startup thread with a stack larger than the
/// platform main thread's (1 MiB on Windows), so a deep recursive parse does
/// not abort the process. 200 frames cost 3.1 MiB at best (1 x 16 KiB) and
/// 9.4 MiB at worst (3 x 16 KiB, unoptimized): above the 2 MiB libtest thread
/// either way, and below the 16 MiB startup stack even at 3x. The best case
/// does not exceed an 8 MiB Linux main stack; that is not what this proves.
#[test]
fn startup_runs_commands_on_a_stack_larger_than_the_main_thread() -> Result<(), String> {
    if std::env::var_os("RIPR_STARTUP_STACK_CHILD").is_some() {
        super::run_startup(|| {
            if consume_stack(200) == 0 {
                return Err("stack probe returned zero".to_owned().into());
            }
            Ok(())
        });
        return Ok(());
    }
    let executable = std::env::current_exe().map_err(|err| err.to_string())?;
    let output = std::process::Command::new(executable)
        .args([
            "--exact",
            "tests::startup_runs_commands_on_a_stack_larger_than_the_main_thread",
            "--nocapture",
        ])
        .env("RIPR_STARTUP_STACK_CHILD", "1")
        // A larger libtest thread would let the probe pass without the fix.
        .env_remove("RUST_MIN_STACK")
        .output()
        .map_err(|err| format!("failed to run stack child: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "stack child failed with {:?}; stderr: {}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(())
}
