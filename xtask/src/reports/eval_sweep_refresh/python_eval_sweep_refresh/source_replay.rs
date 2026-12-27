use super::*;

#[test]
fn exact_preimage_uses_private_postimage_and_existing_postimage_uses_pin() -> Result<(), String> {
    let root = temp_root("source-replay");
    discard_partial_dir(&root);
    let pin = root.join("pin");
    let subject = test_subject("fixture", &build_seed(&pin)?, "pytest_library");
    let scratch = root.join("scratch");
    let source = std::fs::read(pin.join("app.py")).map_err(|e| e.to_string())?;
    // The shared fixture already carries the post-image. The inverse edit
    // makes that same pristine pin a pre-image without modifying the seed.
    let (already, _) = replay::prepare(
        &pin,
        SYNTHETIC_DIFF.as_bytes(),
        &scratch,
        &subject,
        Duration::from_secs(30),
    )?;
    assert_eq!(already, pin);
    let inverse = SYNTHETIC_DIFF.replace(
        "-    if value >= 0:\n+    if value > 0:",
        "-    if value > 0:\n+    if value >= 0:",
    );
    let (tree, input) = replay::prepare(
        &pin,
        inverse.as_bytes(),
        &scratch,
        &subject,
        Duration::from_secs(30),
    )?;
    assert_ne!(tree, pin);
    assert_eq!(
        std::fs::read(input).map_err(|e| e.to_string())?,
        inverse.as_bytes()
    );
    assert_eq!(
        std::fs::read_to_string(tree.join("app.py")).map_err(|e| e.to_string())?,
        String::from_utf8(source.clone())
            .map_err(|e| e.to_string())?
            .replace("value > 0", "value >= 0")
    );
    assert_eq!(
        std::fs::read(pin.join("app.py")).map_err(|e| e.to_string())?,
        source
    );
    assert!(git(&pin, &["status", "--porcelain"])?.is_empty());
    discard_partial_dir(&root);
    Ok(())
}

#[test]
fn replay_refuses_shifted_mixed_and_inconsistent_source_evidence() -> Result<(), String> {
    let root = temp_root("source-mismatch");
    discard_partial_dir(&root);
    let pin = root.join("pin");
    let subject = test_subject("fixture", &build_seed(&pin)?, "pytest_library");
    let scratch = root.join("scratch");
    for (hunks, diagnostic) in [
        // The post-image text exists elsewhere in the source.
        (
            "@@ -3 +3 @@\n-    if value >= 0:\n+    if value > 0:\n",
            "neither side",
        ),
        // The first hunk is post-image, the second is pre-image.
        (
            "@@ -2 +2 @@\n-    if value >= 0:\n+    if value > 0:\n@@ -4 +4 @@\n-    return \"negative\"\n+    return \"other\"\n",
            "neither side",
        ),
        (
            "@@ -2 +3 @@\n-    if value > 0:\n+    if value >= 0:\n",
            "inconsistent",
        ),
        (
            "@@ -4 +4 @@\n-    return \"other\"\n+    return \"negative\"\n\\ No newline at end of file\n",
            "neither side",
        ),
        // An insertion with no surrounding evidence matches both sides.
        ("@@ -1,0 +2 @@\n+    if value > 0:\n", "ambiguous"),
    ] {
        let diff = format!("--- a/app.py\n+++ b/app.py\n{hunks}");
        let error = replay::prepare(
            &pin,
            diff.as_bytes(),
            &scratch,
            &subject,
            Duration::from_secs(30),
        )
        .err()
        .ok_or("unproved replay unexpectedly succeeded")?;
        assert!(error.contains(diagnostic), "{error}");
        assert!(!scratch.join("subjects").exists());
    }
    assert!(git(&pin, &["status", "--porcelain"])?.is_empty());
    discard_partial_dir(&root);
    Ok(())
}

#[test]
fn replay_refuses_oversized_inputs_and_symlinked_source() -> Result<(), String> {
    let root = temp_root("source-replay-bounds");
    discard_partial_dir(&root);
    let pin = root.join("pin");
    let subject = test_subject("fixture", &build_seed(&pin)?, "pytest_library");
    let scratch = root.join("scratch");

    let large_diff = root.join("large.diff");
    let large = std::fs::File::create(&large_diff).map_err(|e| e.to_string())?;
    large.set_len(1024 * 1024 + 1).map_err(|e| e.to_string())?;
    let error = replay::read_diff(&large_diff)
        .err()
        .ok_or("oversized diff admitted")?;
    assert!(error.contains("byte budget"), "{error}");

    let other = root.join("other");
    std::fs::create_dir(&other).map_err(|e| e.to_string())?;
    let large_source = std::fs::File::create(other.join("app.py")).map_err(|e| e.to_string())?;
    large_source
        .set_len(8 * 1024 * 1024 + 1)
        .map_err(|e| e.to_string())?;
    let error = replay::prepare(
        &other,
        SYNTHETIC_DIFF.as_bytes(),
        &scratch,
        &subject,
        Duration::from_secs(30),
    )
    .err()
    .ok_or("oversized source admitted")?;
    assert!(error.contains("byte budget"), "{error}");

    create_dir_link(&other.join("linked"), &pin)?;
    let diff = SYNTHETIC_DIFF.replace("app.py", "linked/app.py");
    let error = replay::prepare(
        &other,
        diff.as_bytes(),
        &scratch,
        &subject,
        Duration::from_secs(30),
    )
    .err()
    .ok_or("linked source admitted")?;
    assert!(error.contains("symbolic link"), "{error}");
    assert!(!scratch.join("subjects").exists());
    assert!(git(&pin, &["status", "--porcelain"])?.is_empty());
    discard_partial_dir(&root);
    Ok(())
}

/// #19516: line endings are compared, not normalized. The same diff that the
/// LF pin satisfies as its post-image is refused once the pinned file carries
/// CRLF, so the clone's checkout policy is what keeps a converting host
/// working, not a looser matcher.
#[test]
fn replay_refuses_a_source_whose_line_endings_differ() -> Result<(), String> {
    let root = temp_root("source-crlf");
    discard_partial_dir(&root);
    let pin = root.join("pin");
    let subject = test_subject("fixture", &build_seed(&pin)?, "pytest_library");
    let scratch = root.join("scratch");
    let diff = "--- a/app.py\n+++ b/app.py\n@@ -2 +2 @@\n-    if value >= 0:\n+    if value > 0:\n";
    let (dir, _) = replay::prepare(
        &pin,
        diff.as_bytes(),
        &scratch,
        &subject,
        Duration::from_secs(30),
    )?;
    assert_eq!(dir, pin, "the LF pin is the declared post-image");
    let source = std::fs::read_to_string(pin.join("app.py")).map_err(|e| e.to_string())?;
    std::fs::write(pin.join("app.py"), source.replace('\n', "\r\n")).map_err(|e| e.to_string())?;
    let error = replay::prepare(
        &pin,
        diff.as_bytes(),
        &scratch,
        &subject,
        Duration::from_secs(30),
    )
    .err()
    .ok_or("a CRLF source unexpectedly matched the LF diff")?;
    assert!(error.contains("neither side"), "{error}");
    discard_partial_dir(&root);
    Ok(())
}
