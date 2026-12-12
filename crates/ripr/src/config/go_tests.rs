use super::super::{check_artifact_config_identity_hash, parse_config};

#[test]
fn parsed_contexts_are_normalized_and_change_the_configuration_identity() -> Result<(), String> {
    let first = parse_config(
        r#"[languages.go]
contexts = [{goos="windows",goarch="arm64"}, {goos="linux",goarch="amd64",tags=["integration","cgo"]}]
"#,
    )?;
    let reordered = parse_config(
        r#"[languages.go]
contexts = [{goos="linux",goarch="amd64",tags=["cgo","integration"]}, {goos="windows",goarch="arm64",tags=[]}]
"#,
    )?;
    let changed = parse_config(
        r#"[languages.go]
contexts = [{goos="linux",goarch="amd64",tags=["integration"]}]
"#,
    )?;
    let absent = parse_config("")?;
    let empty_table = parse_config("[languages.go]")?;
    assert_eq!(first.languages.go, reordered.languages.go);
    assert_eq!(
        first
            .languages
            .go
            .contexts
            .first()
            .map(|row| row.goos.as_str()),
        Some("linux")
    );
    assert_eq!(first.languages.enabled, absent.languages.enabled);
    assert_eq!(
        check_artifact_config_identity_hash(&first),
        check_artifact_config_identity_hash(&reordered)
    );
    assert_ne!(
        check_artifact_config_identity_hash(&first),
        check_artifact_config_identity_hash(&changed)
    );
    assert_ne!(
        check_artifact_config_identity_hash(&changed),
        check_artifact_config_identity_hash(&absent)
    );
    assert_eq!(
        check_artifact_config_identity_hash(&absent),
        check_artifact_config_identity_hash(&empty_table)
    );
    Ok(())
}

#[test]
fn context_budgets_accept_the_boundary_and_refuse_overflow() {
    fn parse_rows(n: usize, tag_count: usize, tag_len: usize) -> bool {
        let rows = (0..n)
            .map(|row| {
                let tags = (0..tag_count)
                    .map(|tag| {
                        let prefix = format!("{row}_{tag}");
                        let padding = "x".repeat(tag_len.saturating_sub(prefix.len()));
                        format!("\"{prefix}{padding}\"")
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                format!(r#"{{goos="linux",goarch="amd64",tags=[{tags}]}}"#)
            })
            .collect::<Vec<_>>()
            .join(",");
        parse_config(&format!("[languages.go]\ncontexts=[{rows}]")).is_ok()
    }
    assert!(parse_rows(32, 1, 8));
    assert!(!parse_rows(33, 1, 8));
    assert!(parse_rows(1, 64, 128));
    assert!(!parse_rows(1, 65, 128));
    assert!(!parse_rows(1, 64, 129));
}

#[test]
fn malformed_repeated_and_spoofed_contexts_fail_to_parse() {
    for value in [
        "[]",
        r#"[{goos="linux",goarch=7}]"#,
        r#"[{goos="not-a-platform",goarch="amd64"}]"#,
        r#"[{goos="linux",goarch="wasm"}]"#,
        r#"[{goos="linux",goarch="amd64",tags=["fast","fast"]}]"#,
        r#"[{goos="linux",goarch="amd64",tags=["windows"]}]"#,
        r#"[{goos="linux",goarch="amd64",tags=["fast||slow"]}]"#,
        r#"[{goos="linux",goarch="amd64",tags=["δοκιμή"]}]"#,
        r#"[{goos="linux",goarch="amd64",tags=["fast\n"]}]"#,
        r#"[{goos="linux",goarch="amd64",extra=true}]"#,
        r#"[{goos="linux",goarch="amd64",tags=["a","b"]},{goos="linux",goarch="amd64",tags=["b","a"]}]"#,
    ] {
        assert!(
            parse_config(&format!("[languages.go]\ncontexts = {value}")).is_err(),
            "{value}"
        );
    }
}
