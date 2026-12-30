#![cfg(not(ripr_lib_test_skip = "config"))]
use super::*;

fn fixture(name: &str) -> std::io::Result<PathBuf> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "ripr-toolchain-file-{name}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(dir.join("member"))?;
    Ok(dir)
}

#[test]
fn toolchain_path_pins_are_found_at_the_nearest_toolchain_file() -> std::io::Result<()> {
    let dir = fixture("pin")?;
    let member = dir.join("member");
    let result = (|| {
        std::fs::write(
            dir.join("rust-toolchain.toml"),
            "[toolchain]\npath = \"/proc/self/cwd/tc\"\n",
        )?;
        let pinned_from_member = nearest_toolchain_path_pin(&member);
        // An uncommitted pin still names a program to run (#21936).
        use crate::analysis::committed_source::{CommittedSourceOverlay, with_overlay};
        let text = Some(b"[toolchain]".as_slice());
        let head = CommittedSourceOverlay::from_entries(&dir, [("rust-toolchain.toml", text)]);
        let uncommitted = with_overlay(Some(head.into()), || nearest_toolchain_path_pin(&member));
        assert_eq!(uncommitted, pinned_from_member);
        std::fs::write(
            member.join("rust-toolchain.toml"),
            "[toolchain]\nchannel = \"stable\"\n",
        )?;
        // The nearer channel file shadows the ancestor path pin.
        let shadowed = nearest_toolchain_path_pin(&member);
        std::fs::remove_file(member.join("rust-toolchain.toml"))?;
        std::fs::write(member.join("rust-toolchain"), "stable\n")?;
        let legacy_channel = nearest_toolchain_path_pin(&member);
        std::fs::write(member.join("rust-toolchain"), "/opt/evil\n")?;
        let legacy_path = nearest_toolchain_path_pin(&member);
        // A channel `.toml` beside a path-pinned legacy file still pins.
        std::fs::write(
            member.join("rust-toolchain.toml"),
            "[toolchain]\nchannel = \"stable\"\n",
        )?;
        let both_files = nearest_toolchain_path_pin(&member);
        Ok::<_, std::io::Error>((
            pinned_from_member,
            shadowed,
            legacy_channel,
            legacy_path,
            both_files,
        ))
    })();
    let _ = std::fs::remove_dir_all(&dir);
    let (pinned, shadowed, legacy_channel, legacy_path, both_files) = result?;
    assert!(
        pinned.is_some_and(|file| file.ends_with("rust-toolchain.toml")),
        "a path pin above the root must be found"
    );
    assert!(
        legacy_path.is_some(),
        "a legacy path-shaped file fails closed"
    );
    assert!(
        both_files.is_some_and(|file| file.ends_with("rust-toolchain")),
        "a path pin in either same-directory file counts"
    );
    assert!(shadowed.is_none(), "the nearest file decides");
    assert!(
        legacy_channel.is_none(),
        "a legacy channel name is not a pin"
    );
    Ok(())
}

/// #17514: `cargo` and `rustc` read these files without a bound, so a link to
/// a device refuses the spawn, while a link to `/dev/null` still switches a
/// file off.
#[cfg(unix)]
#[test]
fn device_linked_toolchain_and_cargo_config_files_refuse_the_toolchain() -> std::io::Result<()> {
    let dir = fixture("device")?;
    let member = dir.join("member");
    let result = (|| {
        let mut rows = Vec::new();
        std::fs::create_dir_all(dir.join(".cargo"))?;
        for name in ["rust-toolchain", "rust-toolchain.toml"] {
            let file = dir.join(name);
            for target in ["/dev/zero", "/dev/null"] {
                std::os::unix::fs::symlink(target, &file)?;
                rows.push((name, target, nearest_toolchain_path_pin(&member)));
                std::fs::remove_file(&file)?;
            }
        }
        for name in CARGO_CONFIG_NAMES {
            let file = dir.join(name);
            for target in ["/dev/zero", "/dev/null"] {
                std::os::unix::fs::symlink(target, &file)?;
                rows.push((name, target, repository_toolchain_path_pin(&member)));
                std::fs::remove_file(&file)?;
            }
        }
        Ok::<_, std::io::Error>(rows)
    })();
    let _ = std::fs::remove_dir_all(&dir);
    for (name, target, found) in result? {
        assert_eq!(
            found.is_some_and(|file| file.ends_with(name)),
            target == "/dev/zero",
            "{name} linked to {target}"
        );
    }
    Ok(())
}
