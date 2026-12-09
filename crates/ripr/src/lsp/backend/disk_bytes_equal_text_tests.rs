#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "lsp"))]
use super::{
    DISK_EQUALITY_READS, cached_disk_content_digest, cached_disk_content_digest_with,
    disk_bytes_equal_text, disk_content_stat_key, reset_disk_equality_read_cache_for_tests,
};

fn temp_disk_path(label: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "ripr-disk-equal-{}-{}-{:?}.txt",
        label,
        std::process::id(),
        std::thread::current().id()
    ))
}

/// Lets the change time (which no writer can set) age out of the racy window.
fn past_racy_window() {
    std::thread::sleep(super::DISK_EQUALITY_RACY_WINDOW * 2);
}

/// Moves the mtime well outside the racy window so the digest is cacheable.
fn backdate(path: &std::path::Path) -> Result<(), String> {
    set_mtime(
        path,
        std::time::SystemTime::now() - std::time::Duration::from_mins(1),
    )
}

fn set_mtime(path: &std::path::Path, when: std::time::SystemTime) -> Result<(), String> {
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .and_then(|file| file.set_modified(when))
        .map_err(|err| format!("set mtime failed: {err}"))
}

#[test]
fn mountinfo_classifies_remote_mounts_by_longest_prefix() {
    let table = "\
24 1 8:1 / / rw - ext4 /dev/sda1 rw
40 24 0:35 / /mnt/share rw - nfs4 srv:/x rw
41 40 8:2 / /mnt/share/local\\040disk rw - ext4 /dev/sdb rw
";
    let fstype = |p: &str| super::mountinfo_fstype_for(table, std::path::Path::new(p));
    assert_eq!(fstype("/work/u/a.rs").as_deref(), Some("ext4"));
    assert_eq!(fstype("/mnt/share/a.rs").as_deref(), Some("nfs4"));
    assert_eq!(
        fstype("/mnt/share/local disk/a.rs").as_deref(),
        Some("ext4")
    );
    assert!(super::fstype_is_remote("nfs4"));
    assert!(super::fstype_is_remote("cifs"));
    assert!(!super::fstype_is_remote("ext4"));
    assert!(!super::fstype_is_remote("tmpfs"));
    assert!(super::fstype_is_remote("fuse.ftpfs"));
    assert!(super::fstype_is_remote("fuse.gvfsd-fuse"));
    assert!(super::fstype_is_remote("fuse"));
    assert!(!super::fstype_is_remote("fuseblk"));
}

#[test]
fn nfs_mount_table_marks_workspace_paths_remote() {
    assert!(super::fstype_is_remote("nfs"));
    let table = "1 0 0:1 / / rw - nfs srv:/ rw\n";
    let fstype = super::mountinfo_fstype_for(table, std::path::Path::new("/w/f.rs"));
    assert!(fstype.is_some_and(|t| super::fstype_is_remote(&t)));
}

#[test]
fn remote_path_digest_is_never_cached_but_local_is() -> Result<(), String> {
    reset_disk_equality_read_cache_for_tests();
    let path = temp_disk_path("remote-admission");
    std::fs::write(&path, "abc").map_err(|err| format!("write failed: {err}"))?;
    backdate(&path)?;
    past_racy_window();
    let meta = std::fs::metadata(&path).map_err(|err| format!("stat failed: {err}"))?;
    let key = disk_content_stat_key(&meta);
    let _ = cached_disk_content_digest_with(&path, &key, false, |_| true);
    let _ = cached_disk_content_digest_with(&path, &key, false, |_| true);
    let remote_reads = DISK_EQUALITY_READS.with(std::cell::Cell::get);
    reset_disk_equality_read_cache_for_tests();
    let _ = cached_disk_content_digest_with(&path, &key, false, |_| false);
    let _ = cached_disk_content_digest_with(&path, &key, false, |_| false);
    let local_reads = DISK_EQUALITY_READS.with(std::cell::Cell::get);
    let _ = std::fs::remove_file(&path);
    if remote_reads != 2 || local_reads != 1 {
        return Err(format!(
            "remote_reads={remote_reads} local_reads={local_reads}"
        ));
    }
    Ok(())
}

#[test]
fn malformed_mountinfo_line_does_not_hide_later_mounts() {
    let table = "garbage\n40 24 0:35 / /mnt/share rw - nfs4 srv:/x rw\n";
    let fstype = super::mountinfo_fstype_for(table, std::path::Path::new("/mnt/share/a"));
    assert_eq!(fstype.as_deref(), Some("nfs4"));
}

#[test]
fn device_and_directory_paths_never_equal_empty_text() {
    reset_disk_equality_read_cache_for_tests();
    // `/dev/zero` stats as length 0, so an empty buffer passes the length
    // check; the unbounded read that followed grew RSS past 5 GB.
    #[cfg(target_os = "linux")]
    assert!(!disk_bytes_equal_text(
        std::path::Path::new("/dev/zero"),
        ""
    ));
    assert!(!disk_bytes_equal_text(&std::env::temp_dir(), ""));
}

#[test]
fn regular_file_equality_is_exact() -> Result<(), String> {
    reset_disk_equality_read_cache_for_tests();
    let path = temp_disk_path("exact");
    std::fs::write(&path, "abc").map_err(|err| format!("write failed: {err}"))?;
    let equal = disk_bytes_equal_text(&path, "abc");
    let same_len_different = disk_bytes_equal_text(&path, "abd");
    let shorter = disk_bytes_equal_text(&path, "ab");
    let _ = std::fs::remove_file(&path);
    if !equal || same_len_different || shorter {
        return Err(format!(
            "equal={equal} same_len_different={same_len_different} shorter={shorter}"
        ));
    }
    Ok(())
}

#[test]
fn same_length_buffer_checks_read_unchanged_disk_once() -> Result<(), String> {
    reset_disk_equality_read_cache_for_tests();
    let path = temp_disk_path("read-once");
    std::fs::write(&path, "abc").map_err(|err| format!("write failed: {err}"))?;
    backdate(&path)?;
    past_racy_window();
    assert!(!disk_bytes_equal_text(&path, "abd"));
    assert!(!disk_bytes_equal_text(&path, "abe"));
    assert!(!disk_bytes_equal_text(&path, "abx"));
    let reads = DISK_EQUALITY_READS.with(std::cell::Cell::get);
    let _ = std::fs::remove_file(&path);
    // Off Unix the cache is bypassed, so each of the three checks rereads.
    let expected = if cfg!(unix) { 1 } else { 3 };
    if reads != expected {
        return Err(format!("expected {expected} disk reads, got {reads}"));
    }
    Ok(())
}

/// #13839: libtest runs this module's tests as threads of one process and
/// the digest cache is process-wide. A reset that cleared the cache evicted
/// a peer test's entry between its lookups, and that peer then counted a
/// second disk read. The reset here stands in for the peer: a cached
/// digest must survive it and be served without another read.
#[test]
fn peer_reset_keeps_a_cached_disk_digest() -> Result<(), String> {
    reset_disk_equality_read_cache_for_tests();
    let path = temp_disk_path("peer-reset");
    std::fs::write(&path, "abc").map_err(|err| format!("write failed: {err}"))?;
    backdate(&path)?;
    past_racy_window();
    let meta = std::fs::metadata(&path).map_err(|err| format!("stat failed: {err}"))?;
    let key = disk_content_stat_key(&meta);
    let first = cached_disk_content_digest_with(&path, &key, false, |_| false);
    let first_reads = DISK_EQUALITY_READS.with(std::cell::Cell::get);
    reset_disk_equality_read_cache_for_tests();
    let second = cached_disk_content_digest_with(&path, &key, false, |_| false);
    let reads_after_reset = DISK_EQUALITY_READS.with(std::cell::Cell::get);
    let _ = std::fs::remove_file(&path);
    if first.is_none() || first != second || first_reads != 1 || reads_after_reset != 0 {
        return Err(format!(
            "first_reads={first_reads} reads_after_reset={reads_after_reset} digests_equal={}",
            first == second
        ));
    }
    Ok(())
}

#[test]
fn disk_rewrite_rereads_and_finds_equality() -> Result<(), String> {
    reset_disk_equality_read_cache_for_tests();
    let path = temp_disk_path("rewrite");
    std::fs::write(&path, "abc").map_err(|err| format!("write failed: {err}"))?;
    if !disk_bytes_equal_text(&path, "abc") {
        return Err("initial equality check failed".to_string());
    }
    std::fs::write(&path, "abd").map_err(|err| format!("rewrite failed: {err}"))?;
    // The cache key is (len, mtime, ino). A same-length rewrite inside one
    // filesystem timestamp tick (coarse on Windows and some Linux
    // filesystems) keeps the key, so move the mtime explicitly: the test
    // asserts that a changed key rereads, not how fine the clock is.
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .and_then(|file| {
            file.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5))
        })
        .map_err(|err| format!("mtime bump failed: {err}"))?;
    if !disk_bytes_equal_text(&path, "abd") {
        return Err("post-rewrite equality check failed".to_string());
    }
    let reads = DISK_EQUALITY_READS.with(std::cell::Cell::get);
    let _ = std::fs::remove_file(&path);
    if reads != 2 {
        return Err(format!(
            "expected two disk reads after rewrite, got {reads}"
        ));
    }
    Ok(())
}

/// #12046: a writer that rewrites in place with the same length and puts the
/// old mtime back leaves (len, mtime, ino) unchanged and the mtime outside the
/// racy window. Unix keys include the inode change time; off Unix the cache
/// is bypassed. Runs on every platform, including the Windows lane.
#[test]
fn same_length_rewrite_with_restored_old_mtime_is_reread() -> Result<(), String> {
    reset_disk_equality_read_cache_for_tests();
    let path = temp_disk_path("restored-mtime");
    let old = std::time::SystemTime::now() - std::time::Duration::from_mins(1);
    std::fs::write(&path, "abc").map_err(|err| format!("write failed: {err}"))?;
    set_mtime(&path, old)?;
    past_racy_window();
    let first = disk_bytes_equal_text(&path, "abc");
    std::fs::write(&path, "abd").map_err(|err| format!("rewrite failed: {err}"))?;
    set_mtime(&path, old)?;
    let second = disk_bytes_equal_text(&path, "abd");
    let stale = disk_bytes_equal_text(&path, "abc");
    let _ = std::fs::remove_file(&path);
    if !first || !second || stale {
        return Err(format!(
            "first={first} second={second} stale_abc_still_equal={stale}"
        ));
    }
    Ok(())
}

/// #12046: two same-length writes inside one timestamp tick leave the stat
/// key unchanged. The rewrite must still be seen. Fails without the racy
/// window: the second call would hit the digest cached for the first write.
#[test]
fn same_length_rewrite_with_unchanged_stat_key_is_reread() -> Result<(), String> {
    reset_disk_equality_read_cache_for_tests();
    let path = temp_disk_path("same-tick");
    let tick = std::time::SystemTime::now();
    std::fs::write(&path, "abc").map_err(|err| format!("write failed: {err}"))?;
    set_mtime(&path, tick)?;
    let first = disk_bytes_equal_text(&path, "abc");
    std::fs::write(&path, "abd").map_err(|err| format!("rewrite failed: {err}"))?;
    set_mtime(&path, tick)?;
    let second = disk_bytes_equal_text(&path, "abd");
    let stale = disk_bytes_equal_text(&path, "abc");
    let _ = std::fs::remove_file(&path);
    if !first || !second || stale {
        return Err(format!(
            "first={first} second={second} stale_abc_still_equal={stale}"
        ));
    }
    Ok(())
}

/// A key cached by an earlier cacheable lookup must not answer a later
/// bypass lookup: the cache check comes after the bypass decision.
#[test]
fn bypass_lookup_ignores_previously_cached_key() -> Result<(), String> {
    reset_disk_equality_read_cache_for_tests();
    let path = temp_disk_path("bypass-after-cached");
    std::fs::write(&path, "abc").map_err(|err| format!("write failed: {err}"))?;
    backdate(&path)?;
    let meta = std::fs::metadata(&path).map_err(|err| format!("stat failed: {err}"))?;
    let key = disk_content_stat_key(&meta);
    let cached = cached_disk_content_digest(&path, &key, false);
    // Same-length rewrite; the key handed in is the old one, as a coarse
    // timestamp collision would produce.
    std::fs::write(&path, "abd").map_err(|err| format!("rewrite failed: {err}"))?;
    let bypassed = cached_disk_content_digest(&path, &key, true);
    let _ = std::fs::remove_file(&path);
    if cached.is_none() || bypassed.is_none() || cached == bypassed {
        return Err(format!("cached={cached:?} bypassed={bypassed:?}"));
    }
    Ok(())
}
