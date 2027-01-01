//! `ripr doctor` names unanalyzed source languages, but a virtualenv's shell
//! activation scripts are not repository source (#15283).

use std::fs;
use std::path::Path;
use std::process::Command;

fn write(root: &Path, relative: &str, text: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    fs::write(path, text).map_err(|err| err.to_string())
}

fn doctor_stdout(root: &Path) -> Result<String, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["doctor", "--root"])
        .arg(root)
        .output()
        .map_err(|err| err.to_string())?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[test]
fn doctor_census_skips_virtualenvs_but_still_counts_real_scripts() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("ripr-doctor-venv-census-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    write(&dir, "pyproject.toml", "[project]\nname = \"demo\"\n")?;
    write(&dir, "src/demo.py", "def f(x):\n    return x\n")?;
    // A conventionally named venv, and a custom-named one only the marker finds.
    write(&dir, ".venv/pyvenv.cfg", "home = /usr/bin\n")?;
    write(&dir, ".venv/bin/activate.ps1", "# activate\n")?;
    write(&dir, "custom-env/pyvenv.cfg", "home = /usr/bin\n")?;
    write(&dir, "custom-env/bin/activate.ps1", "# activate\n")?;

    let venv_only = doctor_stdout(&dir)?;
    assert!(
        !venv_only.contains("Unanalyzed languages"),
        "virtualenv scripts must not be counted:\n{venv_only}"
    );

    // Discriminating positive: a real script outside any venv is still named.
    write(&dir, "scripts/deploy.ps1", "Write-Host hi\n")?;
    let with_script = doctor_stdout(&dir)?;
    assert!(
        with_script.contains("Unanalyzed languages: PowerShell (1 file(s))"),
        "a repository script must still be counted exactly once:\n{with_script}"
    );
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

/// #17341: on a `src/`-layout project the printed pytest command fails at
/// import until the project is installed into the verify interpreter, so the
/// passing pytest line names that step. An editable install already present
/// in the project virtualenv clears it. A build without `lang-python` cannot
/// print that command: it says the adapter is missing and names no pytest step.
#[cfg(not(windows))]
#[test]
fn doctor_names_the_install_a_src_layout_project_needs_before_verifying() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("ripr-doctor-src-layout-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    write(&dir, "pyproject.toml", "[project]\nname = \"shop\"\n")?;
    write(&dir, "src/shop/__init__.py", "")?;
    write(
        &dir,
        "src/shop/price.py",
        "def over(n):\n    return n > 10\n",
    )?;
    write(
        &dir,
        "tests/test_price.py",
        "from shop.price import over\n\n\ndef test_over():\n    assert over(11)\n",
    )?;
    write(&dir, ".venv/pyvenv.cfg", "home = /usr/bin\n")?;
    write(&dir, ".venv/bin/python", "")?;
    let site = ".venv/lib/python3.13/site-packages";
    write(&dir, &format!("{site}/pytest/__init__.py"), "")?;
    write(&dir, &format!("{site}/pytest-9.2.0.dist-info/METADATA"), "")?;

    if !cfg!(feature = "lang-python") {
        let screen = doctor_stdout(&dir)?;
        assert!(
            screen.contains("python (preview) [adapter not compiled]")
                && !screen.contains("verify-route runtime: pytest"),
            "a build without the Python adapter names no pytest step:\n{screen}"
        );
        let _ = fs::remove_dir_all(&dir);
        return Ok(());
    }

    let pytest_line = |screen: &str| -> Result<String, String> {
        screen
            .lines()
            .find(|line| line.contains("python verify-route runtime: pytest"))
            .map(str::to_string)
            .ok_or_else(|| format!("doctor printed no pytest line:\n{screen}"))
    };
    let hint = "src layout: install the project into that interpreter before running the printed verify command (`";
    let needs_install = pytest_line(&doctor_stdout(&dir)?)?;
    assert!(
        needs_install.contains("project virtualenv")
            && needs_install.contains(hint)
            && needs_install.contains(".venv/bin/python -m pip install -e "),
        "the passing pytest line names the editable install:\n{needs_install}"
    );

    // Discriminating control: the package is installed, so nothing to add.
    write(&dir, &format!("{site}/__editable__.shop-0.1.0.pth"), "")?;
    let installed = pytest_line(&doctor_stdout(&dir)?)?;
    assert!(
        installed.contains("project virtualenv") && !installed.contains("src layout"),
        "an installed project gets no install step:\n{installed}"
    );
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}
