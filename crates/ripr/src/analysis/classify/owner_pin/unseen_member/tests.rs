#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_pin"))]
use super::*;

fn member(name: &str) -> Result<PathBuf, String> {
    let dir =
        std::env::temp_dir().join(format!("ripr-unseen-member-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).map_err(|e| e.to_string())?;
    dir.canonicalize().map_err(|e| e.to_string())
}

#[test]
fn reads_refuse_non_regular_and_oversized_files_before_loading_them() -> Result<(), String> {
    let dir = member("read")?;
    let result = (|| -> Result<(), String> {
        let file = dir.join("src/lib.rs");
        std::fs::write(&file, "pub fn a() {}\n").map_err(|e| e.to_string())?;
        let len = "pub fn a() {}\n".len();
        assert_eq!(read_regular(&file, len).map(|b| b.len()), Some(len));
        assert_eq!(
            read_regular(&file, len - 1),
            None,
            "one byte over the limit"
        );
        assert_eq!(
            read_regular(&dir.join("src"), usize::MAX - 1),
            None,
            "a directory"
        );
        // The member budget is charged before the read: with fewer bytes
        // left than the file holds, it is refused and nothing is charged.
        let mut spent = MEMBER_BYTES - (len - 1);
        assert_eq!(read_bounded(&file, &mut spent), None);
        assert_eq!(spent, MEMBER_BYTES - (len - 1));
        let mut spent = MEMBER_BYTES - len;
        assert!(read_bounded(&file, &mut spent).is_some());
        assert_eq!(spent, MEMBER_BYTES);
        #[cfg(unix)]
        {
            let link = dir.join("src/link.rs");
            std::os::unix::fs::symlink(&file, &link).map_err(|e| e.to_string())?;
            assert_eq!(read_regular(&link, usize::MAX - 1), None, "a symlink");
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

/// #20685: rust-url's members each link `LICENSE-MIT -> ../LICENSE-MIT`.
#[cfg(unix)]
#[test]
fn only_a_link_that_carries_no_rust_keeps_the_member_walk() -> Result<(), String> {
    let dir = member("links")?;
    let result = (|| -> Result<(), String> {
        std::fs::write(dir.join("src/lib.rs"), "pub fn a() {}\n").map_err(|e| e.to_string())?;
        std::fs::write(dir.join("NOTICE"), "notice\n").map_err(|e| e.to_string())?;
        for (link, target, read) in [
            ("LICENSE-MIT", "NOTICE", true),
            ("src/linked.rs", "NOTICE", false),
            ("src/linked.RS", "NOTICE", false),
            ("sub.toml", "src/lib.rs", false),
            ("sources", "src", false),
            ("dangling", "missing", false),
        ] {
            let path = dir.join(link);
            std::os::unix::fs::symlink(dir.join(target), &path).map_err(|e| e.to_string())?;
            let files = member_sources(&dir, 8).map(|files| files.len());
            assert_eq!(files, read.then_some(1), "{link}");
            assert_eq!(
                member_mounts_within(&dir, 8, &mut BuildOutput::default()).is_some(),
                read,
                "{link}"
            );
            std::fs::remove_file(&path).map_err(|e| e.to_string())?;
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

#[cfg(target_os = "linux")]
#[test]
fn a_non_regular_rs_entry_refuses_the_member_walk() -> Result<(), String> {
    let dir = member("fifo")?;
    let result = (|| -> Result<(), String> {
        std::fs::write(dir.join("src/lib.rs"), "pub fn a() {}\n").map_err(|e| e.to_string())?;
        assert_eq!(member_sources(&dir, 8).map(|files| files.len()), Some(1));
        nix::unistd::mkfifo(&dir.join("src/pipe.rs"), nix::sys::stat::Mode::S_IRWXU)
            .map_err(|e| e.to_string())?;
        assert_eq!(member_sources(&dir, 8), None, "a FIFO named .rs");
        assert_eq!(
            member_mounts_within(&dir, 8, &mut BuildOutput::default()),
            None
        );
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

#[test]
fn the_file_cap_counts_the_whole_source_closure() -> Result<(), String> {
    let dir = member("closure")?;
    let result = (|| -> Result<(), String> {
        std::fs::write(
            dir.join("src/lib.rs"),
            "mod other;\ninclude!(\"part.in\");\n",
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(dir.join("src/other.rs"), "pub fn b() {}\n").map_err(|e| e.to_string())?;
        std::fs::write(dir.join("src/part.in"), "pub fn c() {}\n").map_err(|e| e.to_string())?;
        // Two `.rs` files fit a cap of two; the included `part.in` makes
        // the closure three files.
        assert_eq!(member_sources(&dir, 2).map(|files| files.len()), Some(2));
        assert_eq!(
            member_mounts_within(&dir, 2, &mut BuildOutput::default()),
            None,
            "closure past the cap"
        );
        assert_eq!(
            member_mounts_within(&dir, 3, &mut BuildOutput::default()),
            Some(BTreeSet::new())
        );
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

#[cfg(target_os = "linux")]
#[test]
fn a_whitespace_bearing_declared_root_is_read_as_cargo_spells_it() -> Result<(), String> {
    let dir = member("spaced-root")?;
    let outside = dir.with_file_name(format!(
        "ripr-unseen-member-spaced-outside-{}.rs",
        std::process::id()
    ));
    let result = (|| -> Result<(), String> {
        std::fs::write(&outside, "pub fn o() {}\n").map_err(|e| e.to_string())?;
        std::fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"m\"\nversion = \"0.0.0\"\n[lib]\npath = \"src/root.in \"\n",
        )
        .map_err(|e| e.to_string())?;
        let mount = format!(
            "#[path = \"../../{}\"]\nmod outside;\n",
            outside.file_name().and_then(|n| n.to_str()).ok_or("name")?
        );
        // Only the exact spelling, trailing space included, exists.
        std::fs::write(dir.join("src/root.in "), mount).map_err(|e| e.to_string())?;
        assert!(!dir.join("src/root.in").exists());
        let target = outside.canonicalize().map_err(|e| e.to_string())?;
        assert_eq!(
            member_mounts_within(&dir, 8, &mut BuildOutput::default()),
            Some(BTreeSet::from([target])),
            "the declared root's mount is seen"
        );
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_file(&outside);
    result
}

#[test]
fn an_oversized_or_non_regular_manifest_refuses() -> Result<(), String> {
    let dir = member("manifest")?;
    let result = (|| -> Result<(), String> {
        assert_eq!(manifest_targets(&dir), Some(Vec::new()), "no manifest");
        std::fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"m\"\nversion = \"0.0.0\"\n",
        )
        .map_err(|e| e.to_string())?;
        assert_eq!(manifest_targets(&dir), Some(Vec::new()));
        let padded = format!(
            "[package]\nname = \"m\"\nversion = \"0.0.0\"\n#{}\n",
            "x".repeat(MANIFEST_BYTES)
        );
        std::fs::write(dir.join("Cargo.toml"), padded).map_err(|e| e.to_string())?;
        assert_eq!(manifest_targets(&dir), None, "manifest past its cap");
        std::fs::remove_file(dir.join("Cargo.toml")).map_err(|e| e.to_string())?;
        std::fs::create_dir(dir.join("Cargo.toml")).map_err(|e| e.to_string())?;
        assert_eq!(manifest_targets(&dir), None, "a directory named Cargo.toml");
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}
