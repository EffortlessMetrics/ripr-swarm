use super::*;

const SHA1_OID: &str = "0123456789abcdef0123456789abcdef01234567";
const SHA256_OID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[test]
fn object_id_parse_accepts_sha1_and_sha256_and_normalizes_case() -> Result<(), String> {
    let sha1 = GitObjectId::parse(SHA1_OID).map_err(|error| error.to_string())?;
    assert_eq!(sha1.as_str(), SHA1_OID);
    assert_eq!(sha1.hash_format(), GitHashFormat::Sha1);
    let sha256 = GitObjectId::parse(SHA256_OID).map_err(|error| error.to_string())?;
    assert_eq!(sha256.hash_format(), GitHashFormat::Sha256);
    let upper =
        GitObjectId::parse(&SHA1_OID.to_ascii_uppercase()).map_err(|error| error.to_string())?;
    assert_eq!(upper.as_str(), SHA1_OID, "hex case is not identity");
    Ok(())
}

#[test]
fn object_id_parse_rejects_malformed_ids() {
    for value in [
        "",
        "abc",
        &"a".repeat(39),
        &"a".repeat(41),
        &"g".repeat(40),
        "not an oid",
    ] {
        assert_eq!(
            GitObjectId::parse(value),
            Err(GitCandidateSubjectError::ObjectIdMalformed {
                value: value.to_string()
            }),
            "value {value:?} must not parse"
        );
    }
}

#[test]
fn treeish_accepts_ref_expressions_and_object_ids() -> Result<(), String> {
    for value in ["HEAD~3", "refs/tags/v1.2.3", SHA1_OID, "main"] {
        let treeish = GitTreeish::new(value).map_err(|error| error.to_string())?;
        assert_eq!(treeish.as_str(), value, "value {value:?} must parse");
    }
    Ok(())
}

#[test]
fn treeish_rejects_empty_option_and_component_shapes() {
    for value in [
        "",
        "-o",
        "--global-option",
        "two words",
        "a..b",
        "a\tb",
        &"x".repeat(257),
    ] {
        assert_eq!(
            GitTreeish::new(value),
            Err(GitCandidateSubjectError::TreeishMalformed {
                value: value.to_string()
            }),
            "value {value:?} must not parse"
        );
    }
}

#[test]
fn empty_tree_base_carries_no_hash_constant() -> Result<(), String> {
    // The model must not hardcode one empty-tree OID: SHA-1 and SHA-256
    // repositories name the empty tree differently, and resolution is
    // #3277's job. `EmptyTree` is a unit variant, so a subject built on
    // it cannot carry any tree identity but the marker itself.
    let candidate_tree = GitObjectId::parse(SHA1_OID).map_err(|error| error.to_string())?;
    let subject = GitCandidateSubject::new(
        std::path::Path::new("/repo"),
        GitCandidateBase::EmptyTree,
        candidate_tree.clone(),
    );
    assert_eq!(subject.base, GitCandidateBase::EmptyTree);
    assert_eq!(
        subject,
        GitCandidateSubject {
            repository_root: std::path::PathBuf::from("/repo"),
            base: GitCandidateBase::EmptyTree,
            candidate_tree,
            diff_semantics: GitCandidateDiffSemantics::DirectTreeToTree,
        }
    );
    Ok(())
}

#[test]
fn error_display_names_each_failure_class() {
    let cases = [
        (
            GitCandidateSubjectError::ObjectIdMalformed {
                value: "zz".to_string(),
            },
            "malformed object ID",
        ),
        (
            GitCandidateSubjectError::TreeishMalformed {
                value: "-x".to_string(),
            },
            "malformed treeish",
        ),
        (
            GitCandidateSubjectError::RepositoryRootInvalid {
                root: "/gone".to_string(),
            },
            "missing or not a directory",
        ),
        (
            GitCandidateSubjectError::DiffFileConflict {
                diff_file: "a.diff".to_string(),
            },
            "conflicts with the external diff file",
        ),
        (
            GitCandidateSubjectError::BaseConflict {
                base: "origin/main".to_string(),
            },
            "conflicts with the top-level base",
        ),
        (
            GitCandidateSubjectError::ExecutionUnsupported,
            "not executable",
        ),
        (
            GitCandidateSubjectError::ExecutionTimedOut {
                operation: "git show".to_string(),
                timeout_ms: 30_000,
                spawned: true,
            },
            "timed out",
        ),
    ];
    for (error, fragment) in cases {
        let text = error.to_string();
        assert!(
            text.contains(fragment),
            "display {text:?} missing {fragment:?}"
        );
        assert!(!error.as_str().is_empty());
    }
}

#[test]
fn debug_output_states_identity_not_results() -> Result<(), String> {
    let subject = GitCandidateSubject::new(
        std::path::Path::new("/repo"),
        GitCandidateBase::Treeish(GitTreeish::new("HEAD~1").map_err(|error| error.to_string())?),
        GitObjectId::parse(SHA256_OID).map_err(|error| error.to_string())?,
    );
    let debug = format!("{subject:?}");
    assert!(debug.contains("repository_root"));
    assert!(
        !debug.to_lowercase().contains("ran"),
        "debug form must not claim analysis ran: {debug:?}"
    );
    Ok(())
}

#[test]
fn object_id_parse_rejects_one_non_hex_byte_among_hex() {
    let value = format!("{}g", &SHA1_OID[..39]);
    assert_eq!(
        GitObjectId::parse(&value),
        Err(GitCandidateSubjectError::ObjectIdMalformed {
            value: value.clone()
        })
    );
}

#[test]
fn treeish_length_limit_admits_exactly_the_maximum() {
    let at_limit = "a".repeat(MAX_TREEISH_LENGTH);
    assert_eq!(
        GitTreeish::new(&at_limit).map(|treeish| treeish.as_str().len()),
        Ok(MAX_TREEISH_LENGTH)
    );
    let over_limit = "a".repeat(MAX_TREEISH_LENGTH + 1);
    assert_eq!(
        GitTreeish::new(&over_limit),
        Err(GitCandidateSubjectError::TreeishMalformed {
            value: over_limit.clone()
        })
    );
}

#[test]
fn each_failure_class_has_its_own_reason_label() {
    let cases = [
        (
            GitCandidateSubjectError::ObjectIdMalformed {
                value: "zz".to_string(),
            },
            "object_id_malformed",
        ),
        (
            GitCandidateSubjectError::TreeishMalformed {
                value: "-x".to_string(),
            },
            "treeish_malformed",
        ),
        (
            GitCandidateSubjectError::RepositoryRootInvalid {
                root: "/gone".to_string(),
            },
            "repository_root_invalid",
        ),
        (
            GitCandidateSubjectError::DiffFileConflict {
                diff_file: "a.diff".to_string(),
            },
            "diff_file_conflict",
        ),
        (
            GitCandidateSubjectError::BaseConflict {
                base: "origin/main".to_string(),
            },
            "base_conflict",
        ),
        (
            GitCandidateSubjectError::ExecutionFailed {
                detail: "git read-tree failed".to_string(),
            },
            "execution_failed",
        ),
        (
            GitCandidateSubjectError::ExecutionTimedOut {
                operation: "git show".to_string(),
                timeout_ms: 30_000,
                spawned: true,
            },
            "execution_timed_out",
        ),
        (
            GitCandidateSubjectError::ExecutionUnsupported,
            "execution_unsupported",
        ),
    ];
    for (error, label) in cases {
        assert_eq!(error.as_str(), label, "{error:?}");
    }
}

#[test]
fn object_ids_and_treeishes_display_as_their_stored_value() -> Result<(), String> {
    let upper = SHA1_OID.to_ascii_uppercase();
    let object = GitObjectId::parse(&upper).map_err(|error| error.to_string())?;
    assert_eq!(object.to_string(), SHA1_OID, "displays the normalized hex");
    let treeish = GitTreeish::new("origin/main~2").map_err(|error| error.to_string())?;
    assert_eq!(treeish.to_string(), "origin/main~2");
    Ok(())
}
