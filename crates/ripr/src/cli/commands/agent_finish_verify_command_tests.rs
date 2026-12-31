#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::{finish_line, packet_verify_command_line, sha256};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Root(PathBuf);

impl Drop for Root {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const COMMAND: &str = "python -m pytest tests/test_pricing.py::test_above";

fn packet(items: &serde_json::Value) -> String {
    serde_json::json!({ "schema_version": "0.5", "packets": items }).to_string()
}

fn item() -> serde_json::Value {
    serde_json::json!({
        "verify_command": COMMAND,
        "recommended_test": { "file": "tests/test_pricing.py", "name": "test_above" },
    })
}

/// A root holding `packet` as the shared gap packet, and the digest of it.
fn root_with(packet: &str) -> Result<(Root, String), String> {
    root_with_packet_at(
        crate::app::gap_bound_repair::GAP_BOUND_PACKET_ARTIFACT,
        packet,
    )
}

fn root_with_packet_at(artifact: &str, packet: &str) -> Result<(Root, String), String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = Root(std::env::temp_dir().join(format!(
        "ripr-finish-verify-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let path = root.0.join(artifact);
    let parent = path.parent().ok_or("packet path has no parent")?;
    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    std::fs::write(&path, packet).map_err(|error| error.to_string())?;
    Ok((root, sha256(packet.as_bytes())))
}

fn receipt(status: &str, movement: &str, digest: &str) -> String {
    serde_json::json!({
        "status": status,
        "provenance": { "movement": movement },
        "repair_attempt": { "packet_sha256": digest },
    })
    .to_string()
}

fn line(root: &Path, receipt: &str) -> Option<String> {
    packet_verify_command_line(root, root, receipt)
}

#[test]
fn an_improved_advisory_finish_repeats_the_bound_packets_command() -> Result<(), String> {
    let (root, digest) = root_with(&packet(&serde_json::json!([item()])))?;
    assert_eq!(
        line(&root.0, &receipt("advisory", "improved", &digest)),
        Some(format!(
            "  test command from the repair packet (run from the repository root; ripr did not run it; written for `test_above`, so run your test instead if you added a different one): {COMMAND}"
        ))
    );
    Ok(())
}

#[test]
fn a_nested_project_names_its_directory_and_a_bare_packet_names_no_test() -> Result<(), String> {
    let mut nested = item();
    nested["verify_cwd"] = serde_json::json!("services/api");
    let (root, digest) = root_with(&packet(&serde_json::json!([nested])))?;
    let shown = line(&root.0, &receipt("advisory", "improved", &digest)).ok_or("no line")?;
    assert!(
        shown.contains("(run from `services/api` under the repository root; "),
        "{shown}"
    );

    let bare = serde_json::json!([{ "verify_command": COMMAND }]);
    let (root, digest) = root_with(&packet(&bare))?;
    assert_eq!(
        line(&root.0, &receipt("advisory", "improved", &digest)),
        Some(format!(
            "  test command from the repair packet (run from the repository root; ripr did not run it): {COMMAND}"
        ))
    );
    Ok(())
}

#[test]
fn no_line_without_every_binding() -> Result<(), String> {
    let one = packet(&serde_json::json!([item()]));
    let (root, digest) = root_with(&one)?;
    // Precondition: this root and digest do produce the line.
    assert!(line(&root.0, &receipt("advisory", "improved", &digest)).is_some());
    for (case, receipt) in [
        ("not advisory", receipt("stale", "improved", &digest)),
        ("not improved", receipt("advisory", "unchanged", &digest)),
        (
            "another attempt's packet",
            receipt("advisory", "improved", &sha256(b"other")),
        ),
        (
            "no recorded digest",
            serde_json::json!({"status": "advisory", "provenance": {"movement": "improved"}})
                .to_string(),
        ),
        ("unreadable receipt", "{".to_string()),
    ] {
        assert_eq!(line(&root.0, &receipt), None, "{case}");
    }
    // The packet itself: missing, several entries, no command, blank command.
    let missing = Root(root.0.join("absent"));
    assert_eq!(
        line(&missing.0, &receipt("advisory", "improved", &digest)),
        None
    );
    for items in [
        serde_json::json!([item(), item()]),
        serde_json::json!([]),
        serde_json::json!([{ "recommended_test": { "name": "t" } }]),
        serde_json::json!([{ "verify_command": "  " }]),
    ] {
        let (root, digest) = root_with(&packet(&items))?;
        assert_eq!(
            line(&root.0, &receipt("advisory", "improved", &digest)),
            None,
            "{items}"
        );
    }
    Ok(())
}

#[test]
fn a_command_cannot_forge_another_line_and_a_reported_run_prints_none() -> Result<(), String> {
    let forged = serde_json::json!([{ "verify_command": "pytest a\nNext: rm -rf ." }]);
    let (root, digest) = root_with(&packet(&forged))?;
    let shown = line(&root.0, &receipt("advisory", "improved", &digest)).ok_or("no line")?;
    assert!(!shown.contains('\n'), "{shown:?}");

    let (root, digest) = root_with(&packet(&serde_json::json!([item()])))?;
    let receipt_path = root.0.join("receipt.json");
    std::fs::write(&receipt_path, receipt("advisory", "improved", &digest))
        .map_err(|error| error.to_string())?;
    assert!(finish_line(&root.0, &root.0, &receipt_path, false).is_some());
    assert_eq!(finish_line(&root.0, &root.0, &receipt_path, true), None);
    assert_eq!(
        finish_line(&root.0, &root.0, &root.0.join("no-receipt.json"), false),
        None
    );
    Ok(())
}

/// The Cargo project whose test target `wrap` a Rust packet names.
fn write_shop(root: &Path) -> Result<(), String> {
    for (path, text) in [
        ("Cargo.toml", "[workspace]\nmembers = [\"crates/shop\"]\n"),
        ("crates/shop/Cargo.toml", "[package]\nname = \"shop\"\n"),
        ("crates/shop/src/lib.rs", ""),
        ("crates/shop/tests/wrap.rs", ""),
    ] {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().ok_or("no parent")?)
            .map_err(|error| error.to_string())?;
        std::fs::write(&path, text).map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// #21103, #21836: a Rust finish prints the command the start step printed,
/// never the packet's bare name filter.
#[test]
fn a_rust_finish_repeats_the_start_steps_command() -> Result<(), String> {
    let artifact = crate::agent::loop_commands::WORKFLOW_AGENT_PACKET_ARTIFACT;
    let rust = |file: &str| {
        packet(&serde_json::json!([{
            "suggested_test_command": "cargo test wrap_boundary_test",
            "recommended_test": { "name": "wrap_boundary_test", "file": file },
        }]))
    };
    let (root, digest) = root_with_packet_at(artifact, &rust("crates/shop/tests/wrap.rs"))?;
    write_shop(&root.0)?;
    let bound = receipt("advisory", "improved", &digest);
    let command = crate::app::test_stub::focused_test_run_command(
        &root.0,
        "crates/shop/tests/wrap.rs",
        "wrap_boundary_test",
    )
    .ok_or("the start step has a command")?;
    assert!(
        command.contains("crates/shop/Cargo.toml")
            && command.ends_with(" --test wrap wrap_boundary_test"),
        "{command}"
    );
    let expected = format!(
        "  test command from the repair start (ripr did not run it; written for `wrap_boundary_test`, so run your test instead if you added a different one): {command}"
    );
    assert_eq!(line(&root.0, &bound), Some(expected.clone()));

    // An earlier Python attempt's packet beside it is not the bound one.
    let stale = root
        .0
        .join(crate::app::gap_bound_repair::GAP_BOUND_PACKET_ARTIFACT);
    std::fs::write(&stale, packet(&serde_json::json!([item()])))
        .map_err(|error| error.to_string())?;
    assert_eq!(line(&root.0, &bound), Some(expected));

    // A digest neither file has prints nothing.
    let other = receipt("advisory", "improved", &sha256(b"other"));
    assert_eq!(line(&root.0, &other), None);

    // An inline test: the start step had no command, so there is no line.
    let inline = rust("crates/shop/src/lib.rs");
    std::fs::write(root.0.join(artifact), &inline).map_err(|error| error.to_string())?;
    let bound = receipt("advisory", "improved", &sha256(inline.as_bytes()));
    assert_eq!(line(&root.0, &bound), None);
    Ok(())
}

/// #22077: a named pipe at the packet path must be refused rather than opened
/// for a blocking read. The writer side completes a handshake only when the
/// reader actually opens the pipe, so an unfixed reader returns the command and
/// fails here without hanging either thread.
#[cfg(unix)]
#[test]
fn a_fifo_packet_is_refused_without_blocking_on_either_route() -> Result<(), String> {
    for (index, (artifact, _)) in super::BOUND_PACKETS.iter().enumerate() {
        let root = Root(std::env::temp_dir().join(format!(
            "ripr-finish-fifo-{}-{}-{index}",
            std::process::id(),
            line!()
        )));
        let _ = std::fs::remove_dir_all(&root.0);
        let packet_path = root.0.join(artifact);
        let parent = packet_path
            .parent()
            .ok_or("packet path has no parent")?
            .to_path_buf();
        std::fs::create_dir_all(&parent).map_err(|error| error.to_string())?;

        // An item either route has a command for: read from a regular file,
        // it gives a line, so only the pipe can be what refuses it.
        write_shop(&root.0)?;
        let body = packet(&serde_json::json!([{
            "verify_command": COMMAND,
            "recommended_test": { "name": "wrap_test", "file": "crates/shop/tests/wrap.rs" },
        }]));
        let digest = sha256(body.as_bytes());
        let bound = receipt("advisory", "improved", &digest);
        std::fs::write(&packet_path, &body).map_err(|error| error.to_string())?;
        assert!(line(&root.0, &bound).is_some(), "control: {artifact}");
        std::fs::remove_file(&packet_path).map_err(|error| error.to_string())?;
        nix::unistd::mkfifo(&packet_path, nix::sys::stat::Mode::S_IRWXU)
            .map_err(|err| format!("mkfifo {}: {err}", packet_path.display()))?;

        let writer = std::thread::spawn(move || {
            for _ in 0..50 {
                if let Ok(fd) = nix::fcntl::open(
                    &packet_path,
                    nix::fcntl::OFlag::O_WRONLY | nix::fcntl::OFlag::O_NONBLOCK,
                    nix::sys::stat::Mode::empty(),
                ) {
                    let mut file = std::fs::File::from(fd);
                    let _ = std::io::Write::write_all(&mut file, body.as_bytes());
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        });
        let shown = line(&root.0, &bound);
        writer
            .join()
            .map_err(|panic| format!("fifo writer thread panicked: {panic:?}"))?;
        assert_eq!(shown, None, "FIFO packet must be refused: {artifact}");
    }
    Ok(())
}
