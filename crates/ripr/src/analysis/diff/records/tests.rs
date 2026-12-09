#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::diff"))]
use super::*;

fn paths(output: &[u8]) -> Result<Vec<PathBuf>, String> {
    parse_git_path_records(output).map_err(|err| err.to_string())
}

fn statuses(output: &[u8]) -> Result<Vec<StatusRecord>, String> {
    parse_git_status_records(output).map_err(|err| err.to_string())
}

#[test]
fn name_only_decodes_rename_space_and_unicode() -> Result<(), String> {
    let output = "renamed.txt\0sp ace.txt\0uni-é.txt\0".as_bytes();
    let decoded = paths(output)?;
    assert_eq!(
        decoded,
        vec![
            PathBuf::from("renamed.txt"),
            PathBuf::from("sp ace.txt"),
            PathBuf::from("uni-é.txt"),
        ]
    );
    Ok(())
}

#[test]
fn name_only_empty_input_is_empty_inventory() -> Result<(), String> {
    assert_eq!(paths(b"")?, Vec::<PathBuf>::new());
    Ok(())
}

#[test]
fn name_only_tolerates_missing_trailing_nul() -> Result<(), String> {
    let decoded = paths(b"a.txt\0b.txt")?;
    assert_eq!(
        decoded,
        vec![PathBuf::from("a.txt"), PathBuf::from("b.txt")]
    );
    Ok(())
}

#[test]
fn name_only_rejects_interior_empty_record() -> Result<(), String> {
    match paths(b"a.txt\0\0b.txt\0") {
        Err(err) => {
            assert_eq!(err, PathRecordError::EmptyPath { record: 1 }.to_string());
            Ok(())
        }
        Ok(decoded) => Err(format!(
            "interior empty record must fail, decoded {decoded:?}"
        )),
    }
}

#[test]
fn name_only_rejects_non_utf8_record() -> Result<(), String> {
    let output = b"ok.txt\0\xffbad\0";
    match paths(output) {
        Err(err) => {
            assert_eq!(
                err,
                PathRecordError::NonUtf8Path {
                    record: 1,
                    offset: 0
                }
                .to_string()
            );
            Ok(())
        }
        Ok(decoded) => Err(format!("non-UTF-8 record must fail, decoded {decoded:?}")),
    }
}

#[test]
fn name_only_keeps_tab_and_control_bytes_verbatim() -> Result<(), String> {
    let decoded = paths(b"a\tb.txt\0")?;
    assert_eq!(decoded, vec![PathBuf::from("a\tb.txt")]);
    Ok(())
}

#[test]
fn status_decodes_modify_and_rename_pair() -> Result<(), String> {
    // Real `git diff --name-status -z` bytes: status fields are
    // NUL-separated with no tabs; renames carry old then new.
    let output = b"R100\0plain.txt\0renamed.txt\0M\0sp ace.txt\0";
    let decoded = statuses(output)?;
    assert_eq!(
        decoded,
        vec![
            StatusRecord {
                status: "R100".to_string(),
                path: PathBuf::from("renamed.txt"),
                renamed_from: Some(PathBuf::from("plain.txt")),
            },
            StatusRecord {
                status: "M".to_string(),
                path: PathBuf::from("sp ace.txt"),
                renamed_from: None,
            },
        ]
    );
    Ok(())
}

#[test]
fn status_empty_input_is_empty_inventory() -> Result<(), String> {
    assert_eq!(statuses(b"")?, Vec::<StatusRecord>::new());
    Ok(())
}

#[test]
fn status_rejects_truncated_rename_pair() -> Result<(), String> {
    match statuses(b"R100\0only-old.txt\0") {
        Err(err) => {
            assert_eq!(
                err,
                PathRecordError::TruncatedRecord {
                    record: 0,
                    status: "R100".to_string()
                }
                .to_string()
            );
            Ok(())
        }
        Ok(decoded) => Err(format!(
            "truncated rename pair must fail, decoded {decoded:?}"
        )),
    }
}

#[test]
fn status_rejects_non_utf8_path() -> Result<(), String> {
    match statuses(b"M\0\xffbad\0") {
        Err(err) => {
            assert_eq!(
                err,
                PathRecordError::NonUtf8Path {
                    record: 0,
                    offset: 0
                }
                .to_string()
            );
            Ok(())
        }
        Ok(decoded) => Err(format!("non-UTF-8 path must fail, decoded {decoded:?}")),
    }
}

#[test]
fn status_rejects_misframed_path_as_status() -> Result<(), String> {
    // `--name-only -z` bytes fed to the status decoder must fail, not
    // decode `Ok` with a path misattributed as a status.
    match statuses(b"src/a.rs\0src/b.rs\0") {
        Err(err) => {
            assert_eq!(
                err,
                PathRecordError::InvalidStatus {
                    record: 0,
                    status: "src/a.rs".to_string()
                }
                .to_string()
            );
            Ok(())
        }
        Ok(decoded) => Err(format!(
            "misframed path-as-status must fail, decoded {decoded:?}"
        )),
    }
}

#[test]
fn status_rejects_rename_shaped_misframing() -> Result<(), String> {
    match statuses(b"README.md\0x\0y\0") {
        Err(err) => {
            assert_eq!(
                err,
                PathRecordError::InvalidStatus {
                    record: 0,
                    status: "README.md".to_string()
                }
                .to_string()
            );
            Ok(())
        }
        Ok(decoded) => Err(format!(
            "rename-shaped misframing must fail, decoded {decoded:?}"
        )),
    }
}

#[test]
fn status_rejects_truncated_non_rename_record() -> Result<(), String> {
    match statuses(b"M\0") {
        Err(err) => {
            assert_eq!(
                err,
                PathRecordError::TruncatedRecord {
                    record: 0,
                    status: "M".to_string()
                }
                .to_string()
            );
            Ok(())
        }
        Ok(decoded) => Err(format!(
            "truncated non-rename record must fail, decoded {decoded:?}"
        )),
    }
}

#[test]
fn status_decodes_copy_pair_with_source() -> Result<(), String> {
    let output = b"C75\0template.txt\0copy.txt\0";
    let decoded = statuses(output)?;
    assert_eq!(
        decoded,
        vec![StatusRecord {
            status: "C75".to_string(),
            path: PathBuf::from("copy.txt"),
            renamed_from: Some(PathBuf::from("template.txt")),
        }]
    );
    Ok(())
}
