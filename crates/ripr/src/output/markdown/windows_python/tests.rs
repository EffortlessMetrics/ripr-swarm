use super::*;
use std::{
    error::Error,
    fs,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[test]
fn windows_pytest_forms_quote_raw_values_and_omit_unrepresentable_routes()
-> Result<(), Box<dyn Error>> {
    let selector = "tests/Pat’s 20% [A].py::test_totals";
    let forms = windows_python_pytest_forms("'odd'", selector).ok_or("missing literal route")?;
    let powershell = forms["powershell"]
        .as_str()
        .ok_or("missing PowerShell form")?;
    assert!(powershell.contains("-LiteralPath './''odd'''"));
    assert!(powershell.contains("Pat’’s 20% [A]"));
    let bash = forms["bash"].as_str().ok_or("missing Bash form")?;
    assert!(bash.contains("MSYS2_ARG_CONV_EXCL='*'"));
    for cwd in [
        "",
        "C:drive-relative",
        "Env:PATH",
        "//?/Volume{example}/tests",
        "../elsewhere",
        "package./nested",
        "dir\nnext",
        "dir\u{202e}",
    ] {
        assert!(
            windows_python_pytest_forms(cwd, selector).is_none(),
            "{cwd:?}"
        );
    }
    for selector in ["", "multiline\nname", "inner\"quote", "-option", "@file"] {
        assert!(
            windows_python_pytest_forms("package", selector).is_none(),
            "{selector:?}"
        );
    }
    let drive = "C:";
    let verbatim = format!(r"\\?\{drive}\a b\tests");
    let absolute =
        windows_python_pytest_forms(&verbatim, selector).ok_or("missing absolute route")?;
    assert!(
        absolute["powershell"]
            .as_str()
            .ok_or("missing absolute PowerShell form")?
            .contains(&format!("-LiteralPath '{drive}/a b/tests'"))
    );
    Ok(())
}

/// Runs `command` in `root` and returns its exit code and stderr. PowerShell
/// writes its error stream as CLIXML with no final newline; on the harness's
/// own stderr that text swallows the start of another test's result row, and
/// the Windows Advisory then refuses the whole log as incomplete evidence.
fn run_from(root: &Path, mut command: Command) -> Result<(i32, String), Box<dyn Error>> {
    let stderr_path = root.join("shell-stderr.txt");
    command
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(fs::File::create(&stderr_path)?)
        .env("PYTHONNOUSERSITE", "1")
        .env_remove("PYTHONPATH");
    let mut child = crate::process_owner::OwnedProcess::spawn(command)?;
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(status) = child.try_wait()? {
            let code = status
                .code()
                .ok_or("shell terminated without an exit code")?;
            let stderr = String::from_utf8_lossy(&fs::read(&stderr_path)?).into_owned();
            return Ok((code, stderr));
        }
        if Instant::now() >= deadline {
            child.terminate_tree().map_err(std::io::Error::other)?;
            return Err("Python shell-form fixture exceeded its deadline".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn exercise_shell(shell: &Path, powershell: bool) -> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let dir = "Renée's [tax] 20% $`";
    let selector = "tests/Pat’s $ totals.py::test_tax";
    let project = root.path().join(dir);
    fs::create_dir(&project)?;
    // A local pytest stand-in records the actual interpreter's arguments.
    // Copied commands must never invoke the project from the wrong directory.
    fs::write(root.path().join("pytest.py"), "raise SystemExit(91)\n")?;
    fs::write(
        project.join("pytest.py"),
        "import json, pathlib, sys\npathlib.Path('observed.json').write_text(json.dumps(sys.argv[1:]), encoding='utf-8')\nraise SystemExit(int(pathlib.Path('status').read_text()))\n",
    )?;
    let mut cases = vec![
        (dir, Some(0), false),
        (dir, Some(23), false),
        ("absent project", None, false),
    ];
    if cfg!(windows) && powershell {
        cases.push((dir, None, true));
    }
    for (cwd, wanted, batch_shim) in cases {
        fs::write(project.join("status"), wanted.unwrap_or(91).to_string())?;
        let forms = windows_python_pytest_forms(cwd, selector).ok_or("missing shell forms")?;
        let mut command = Command::new(shell);
        if batch_shim {
            let shims = root.path().join("shims");
            fs::create_dir(&shims)?;
            fs::write(shims.join("python.cmd"), "@exit /b 91\r\n")?;
            let inherited = std::env::var_os("PATH").ok_or("missing PATH")?;
            let path = std::iter::once(shims).chain(std::env::split_paths(&inherited));
            command.env("PATH", std::env::join_paths(path)?);
        }
        if powershell {
            let form = forms["powershell"]
                .as_str()
                .ok_or("missing PowerShell form")?;
            command.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command"]).arg(format!(
                "$before = $PWD.Path; {form}; $ok = $?; $code = $LASTEXITCODE; if ($ok -ne ($code -eq 0) -or $before -ne $PWD.Path) {{ exit 92 }}; exit $code"
            ));
        } else {
            let form = forms["bash"].as_str().ok_or("missing Bash form")?;
            command.args(["--noprofile", "--norc", "-c"]).arg(format!(
                "before=$PWD; {form}; code=$?; [[ $before == \"$PWD\" ]] || exit 92; exit \"$code\""
            ));
        }
        let (code, stderr) = run_from(root.path(), command)?;
        let observed = project.join("observed.json");
        if let Some(expected) = wanted {
            assert_eq!(code, expected, "{stderr}");
            assert_eq!(
                serde_json::from_slice::<Vec<String>>(&fs::read(&observed)?)?,
                [selector]
            );
            fs::remove_file(observed)?;
        } else {
            assert_eq!(code, 1, "unavailable project verification route: {stderr}");
            assert!(!observed.exists());
        }
    }
    Ok(())
}

#[test]
fn git_bash_pytest_form_preserves_project_selector_and_exit_status() -> Result<(), Box<dyn Error>> {
    #[cfg(windows)]
    let bash = std::env::var_os("ProgramFiles")
        .map(std::path::PathBuf::from)
        .ok_or("missing ProgramFiles")?
        .join("Git/bin/bash.exe");
    #[cfg(not(windows))]
    let bash = std::path::PathBuf::from("bash");
    exercise_shell(&bash, false)
}

#[cfg(windows)]
#[test]
fn windows_powershell_pytest_form_preserves_project_selector_and_exit_status()
-> Result<(), Box<dyn Error>> {
    exercise_shell(Path::new("powershell.exe"), true)
}
