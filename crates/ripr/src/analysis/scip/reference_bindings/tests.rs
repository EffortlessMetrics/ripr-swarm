#![cfg(not(ripr_lib_test_skip = "analysis::scip"))]
use super::*;
use crate::analysis::scip::generated::scip::{Metadata, ProtocolVersion, TextEncoding, ToolInfo};

fn function_span(
    source: &str,
    name: &str,
    ordinal: usize,
) -> Result<std::ops::Range<usize>, String> {
    let parsed = crate::analysis::syntax::parse_clean_source_file(source).ok_or("source parse")?;
    let function = parsed
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| {
            function
                .name()
                .is_some_and(|found| found.text().trim_start_matches("r#") == name)
        })
        .nth(ordinal)
        .ok_or("function identity")?;
    Ok(
        u32::from(function.fn_token().ok_or("fn token")?.text_range().start()) as usize
            ..u32::from(function.syntax().text_range().end()) as usize,
    )
}

#[test]
fn reference_binding_resolves_cross_package_call_to_owner_definition() -> Result<(), String> {
    let temp = tempfile_dir("bindings")?;
    let project = temp.join("workspace");
    std::fs::create_dir_all(project.join("crates/alpha/src")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(project.join("crates/beta/tests")).map_err(|e| e.to_string())?;
    std::fs::write(
        project.join("crates/alpha/src/lib.rs"),
        "pub fn expect_response() -> u32 { 1 }\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(
        project.join("crates/beta/tests/protocol.rs"),
        "fn t() { expect_response(); }\n",
    )
    .map_err(|e| e.to_string())?;
    let owner_symbol = "scip-test crates/alpha/src/lib.rs expect_response().";
    let scoped_owner_symbol = "scip rust-analyzer cargo crate_a 0.1.0 crate_a/score().";
    let index = Index {
        metadata: Some(Metadata {
            version: ProtocolVersion::UnspecifiedProtocolVersion as i32,
            tool_info: Some(ToolInfo {
                name: "fixture".to_string(),
                version: "0.0.1".to_string(),
                arguments: Vec::new(),
            }),
            project_root: "file:///fixture/".to_string(),
            text_document_encoding: TextEncoding::Utf8 as i32,
        }),
        documents: vec![
            Document {
                relative_path: "crates/alpha/src/lib.rs".to_string(),
                occurrences: vec![Occurrence {
                    symbol: owner_symbol.to_string(),
                    range: vec![0, 3, 17],
                    symbol_roles: SymbolRole::Definition as i32,
                    ..Occurrence::default()
                }],
                ..Document::default()
            },
            Document {
                relative_path: "crates/beta/tests/protocol.rs".to_string(),
                position_encoding: PositionEncoding::Utf8CodeUnitOffsetFromLineStart as i32,
                occurrences: vec![Occurrence {
                    symbol: owner_symbol.to_string(),
                    range: vec![0, 9, 24],
                    symbol_roles: SymbolRole::ReadAccess as i32,
                    ..Occurrence::default()
                }],
                ..Document::default()
            },
            Document {
                relative_path: "crates/alpha/src/scoped.rs".to_string(),
                occurrences: vec![Occurrence {
                    symbol: scoped_owner_symbol.to_string(),
                    range: vec![0, 3, 8],
                    symbol_roles: SymbolRole::Definition as i32,
                    ..Occurrence::default()
                }],
                ..Document::default()
            },
        ],
        ..Index::default()
    };
    let bindings = ScipReferenceBindings::from_index_for_call_span_tests(".", &index);
    assert_eq!(
        simple_symbol_name(scoped_owner_symbol),
        Some("score".to_string())
    );
    assert!(bindings.call_resolves_to_owner(
        &project,
        &project.join("crates/beta/tests/protocol.rs"),
        1,
        "fn t() { expect_response(); }",
        "expect_response",
        &project.join("crates/alpha/src/lib.rs"),
        "expect_response",
        0..0,
        1,
    ));
    assert!(!bindings.call_resolves_to_owner(
        &project,
        &project.join("crates/beta/tests/protocol.rs"),
        1,
        "fn t() { expect_response(); }",
        "expect_response",
        &project.join("crates/alpha/src/lib.rs"),
        "other_name",
        0..0,
        1,
    ));
    assert!(!bindings.call_resolves_to_owner(
        &project,
        &project.join("crates/beta/tests/protocol.rs"),
        1,
        "fn t() { expect_response(); }",
        "expect_response",
        &project.join("crates/alpha/src/lib.rs"),
        "expect_response",
        0..0,
        2,
    ));
    let owner_definition = |line: i32, symbol: &str| Occurrence {
        symbol: symbol.to_string(),
        range: vec![line, 3, 8],
        symbol_roles: SymbolRole::Definition as i32,
        ..Occurrence::default()
    };
    // The call binds the first owner, so only a second same-named owner can
    // withhold the result.
    let score_index = |definitions: Vec<Occurrence>| Index {
        metadata: index.metadata.clone(),
        documents: vec![
            Document {
                relative_path: "crates/alpha/src/lib.rs".to_string(),
                occurrences: definitions,
                ..Document::default()
            },
            Document {
                relative_path: "crates/beta/tests/protocol.rs".to_string(),
                position_encoding: PositionEncoding::Utf8CodeUnitOffsetFromLineStart as i32,
                occurrences: vec![Occurrence {
                    symbol: "scip-test mod_a/score().".to_string(),
                    range: vec![0, 9, 14],
                    ..Occurrence::default()
                }],
                ..Document::default()
            },
        ],
        ..Index::default()
    };
    let resolves_score = |index: &Index| {
        ScipReferenceBindings::from_index_for_call_span_tests(".", index).call_resolves_to_owner(
            &project,
            &project.join("crates/beta/tests/protocol.rs"),
            1,
            "fn t() { score(); }",
            "score",
            &project.join("crates/alpha/src/lib.rs"),
            "score",
            0..0,
            1,
        )
    };
    let first_owner = owner_definition(0, "scip-test mod_a/score().");
    assert!(
        resolves_score(&score_index(vec![first_owner.clone()])),
        "the single owner resolves, so the refusal below comes from the second owner"
    );
    assert!(
        !resolves_score(&score_index(vec![
            first_owner,
            owner_definition(1, "scip-test mod_b/score()."),
        ])),
        "duplicate same-name owners in one file must fail closed"
    );
    std::fs::remove_dir_all(temp).map_err(|e| e.to_string())?;
    Ok(())
}

#[test]
fn same_line_pointer_reference_does_not_resolve_an_unrelated_call() -> Result<(), String> {
    let project = tempfile_dir("same-line")?;
    let owner = project.join("owner.rs");
    let test = project.join("test.rs");
    std::fs::write(&owner, "pub fn score() -> u32 { 1 }").map_err(|e| e.to_string())?;
    let source = "#[test] fn t() { let keep = alpha::score; assert_eq!(score(), 1); }";
    std::fs::write(&test, source).map_err(|e| e.to_string())?;
    let pointer = source.find("alpha::score").ok_or("missing pointer")? + "alpha::".len();
    let call = source.find("score()").ok_or("missing call")?;
    let alpha = "scip rust-analyzer cargo alpha 0.1.0 alpha/score().";
    let beta = "scip rust-analyzer cargo beta 0.1.0 beta/score().";
    let mut index = Index {
        documents: vec![
            Document {
                relative_path: "owner.rs".into(),
                position_encoding: PositionEncoding::Utf8CodeUnitOffsetFromLineStart as i32,
                occurrences: vec![Occurrence {
                    symbol: alpha.into(),
                    range: vec![0, 7, 12],
                    symbol_roles: SymbolRole::Definition as i32,
                    ..Occurrence::default()
                }],
                ..Document::default()
            },
            Document {
                relative_path: "test.rs".into(),
                position_encoding: PositionEncoding::Utf8CodeUnitOffsetFromLineStart as i32,
                occurrences: vec![
                    Occurrence {
                        symbol: alpha.into(),
                        range: vec![0, pointer as i32, (pointer + 5) as i32],
                        ..Occurrence::default()
                    },
                    Occurrence {
                        symbol: beta.into(),
                        range: vec![0, call as i32, (call + 5) as i32],
                        ..Occurrence::default()
                    },
                ],
                ..Document::default()
            },
        ],
        ..Index::default()
    };
    let mut consumed = crate::analysis::consumed_source::ConsumedRustSources::default();
    consumed.record(Path::new("owner.rs"), Some(b"pub fn score() -> u32 { 1 }"));
    consumed.record(Path::new("test.rs"), Some(source.as_bytes()));
    let retained_sources = [
        (Path::new("owner.rs"), "pub fn score() -> u32 { 1 }"),
        (Path::new("test.rs"), source),
    ];
    let resolves = |index: &Index| -> Result<bool, String> {
        use sha2::{Digest, Sha256};
        let bytes = index.encode_to_vec();
        let index_path = project.join("index.scip");
        let manifest_path = project.join("manifest.json");
        std::fs::write(&index_path, &bytes).map_err(|e| e.to_string())?;
        let source_files = ["owner.rs", "test.rs"].into_iter().map(|relative| {
            let source = std::fs::read(project.join(relative)).map_err(|e| e.to_string())?;
            Ok(serde_json::json!({"relative_path": relative, "source_sha256": format!("{:x}", Sha256::digest(&source))}))
        }).collect::<Result<Vec<_>, String>>()?;
        let manifest = serde_json::json!({
            "schema_version": "ripr-scip-admission-manifest-v1",
            "index_sha256": format!("{:x}", Sha256::digest(&bytes)),
            "producer": {"name": "synthetic-span-regression", "version": "1"},
            "project_root_relative": ".", "source_files": source_files,
        });
        std::fs::write(&manifest_path, manifest.to_string()).map_err(|e| e.to_string())?;
        let bindings = ScipReferenceBindings::from_admitted_index(
            &project,
            &index_path,
            &manifest_path,
            &consumed,
            retained_sources,
        )
        .map_err(|error| error.reason())?;
        Ok(bindings.call_resolves_to_owner(
            &project,
            &test,
            1,
            source,
            "score",
            &owner,
            "score",
            function_span("pub fn score() -> u32 { 1 }", "score", 0)?,
            1,
        ))
    };
    assert!(
        !resolves(&index)?,
        "a nearby alpha reference is not the beta call"
    );
    index.documents[1].occurrences[1].symbol = alpha.into();
    assert!(
        resolves(&index)?,
        "the actual call occurrence can resolve alpha"
    );
    index.documents[1].occurrences.push(Occurrence {
        symbol: beta.into(),
        range: vec![0, call as i32, (call + 5) as i32],
        ..Occurrence::default()
    });
    assert!(
        !resolves(&index)?,
        "a contradictory binding at the call stays unknown"
    );
    Ok(())
}

#[test]
fn bindings_use_the_admitted_snapshot_after_index_and_manifest_replacement() -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let project = tempfile_dir("snapshot-replacement")?;
    let source = "pub fn score() -> u32 { 1 }\n#[test] fn t() { score(); }\n";
    let file = project.join("owner.rs");
    std::fs::write(&file, source).map_err(|e| e.to_string())?;
    let line = source.lines().nth(1).ok_or("missing call line")?;
    let call = line.find("score()").ok_or("missing call")?;
    let symbol = "scip rust-analyzer cargo alpha 0.1.0 alpha/score().";
    let index = Index {
        documents: vec![Document {
            relative_path: "owner.rs".into(),
            position_encoding: PositionEncoding::Utf8CodeUnitOffsetFromLineStart as i32,
            occurrences: vec![
                Occurrence {
                    symbol: symbol.into(),
                    range: vec![0, 7, 12],
                    symbol_roles: SymbolRole::Definition as i32,
                    ..Occurrence::default()
                },
                Occurrence {
                    symbol: symbol.into(),
                    range: vec![1, call as i32, (call + 5) as i32],
                    ..Occurrence::default()
                },
            ],
            ..Document::default()
        }],
        ..Index::default()
    };
    let bytes = index.encode_to_vec();
    let index_path = project.join("index.scip");
    let manifest_path = project.join("manifest.json");
    std::fs::write(&index_path, &bytes).map_err(|e| e.to_string())?;
    let manifest = serde_json::json!({
        "schema_version":"ripr-scip-admission-manifest-v1",
        "index_sha256":format!("{:x}",Sha256::digest(&bytes)),
        "producer":{"name":"synthetic-snapshot-regression","version":"1"},
        "project_root_relative":".",
        "source_files":[{"relative_path":"owner.rs","source_sha256":format!("{:x}",Sha256::digest(source.as_bytes()))}]
    });
    std::fs::write(&manifest_path, manifest.to_string()).map_err(|e| e.to_string())?;
    // Capture successful admission before either caller-controlled file
    // changes. Binding construction must consume these owned facts only.
    let mut consumed = crate::analysis::consumed_source::ConsumedRustSources::default();
    consumed.record(Path::new("owner.rs"), Some(source.as_bytes()));
    let snapshot =
        admit_scip_snapshot(&project, &index_path, &manifest_path).map_err(|e| e.reason())?;
    let mut replacement = index;
    replacement.documents[0].occurrences[1].symbol =
        "scip rust-analyzer cargo beta 0.1.0 beta/score().".into();
    std::fs::write(&index_path, replacement.encode_to_vec()).map_err(|e| e.to_string())?;
    let mut replacement_manifest = manifest.clone();
    replacement_manifest["project_root_relative"] = serde_json::json!("..");
    std::fs::write(&manifest_path, replacement_manifest.to_string()).map_err(|e| e.to_string())?;
    let retained_sources = [(Path::new("owner.rs"), source)];
    let bindings =
        ScipReferenceBindings::from_admitted_snapshot(snapshot, &consumed, retained_sources)
            .map_err(|error| error.reason())?;
    assert!(
        bindings.call_resolves_to_owner(
            &project,
            &file,
            2,
            line,
            "score",
            &file,
            "score",
            function_span(source, "score", 0)?,
            1,
        ),
        "retained validated index/root must survive file replacement"
    );
    assert!(
        ScipReferenceBindings::from_admitted_index(
            &project,
            &index_path,
            &manifest_path,
            &consumed,
            retained_sources,
        )
        .is_err(),
        "fresh admission must reject replaced manifest/index"
    );
    // Isolate index identity: restore the original manifest, keeping the
    // replacement index. Its digest mismatch must independently reject.
    std::fs::write(&manifest_path, manifest.to_string()).map_err(|e| e.to_string())?;
    assert!(matches!(
        admit_scip_snapshot(&project, &index_path, &manifest_path),
        Err(ScipAdmissionError::IndexDigestMismatch)
    ));
    std::fs::remove_dir_all(project).map_err(|e| e.to_string())?;
    Ok(())
}

#[test]
fn definitions_bind_only_the_actual_function_span_and_kind() -> Result<(), String> {
    use crate::analysis::consumed_source::ConsumedRustSources;
    use sha2::{Digest, Sha256};
    let project = tempfile_dir("same-file-owner")?;
    let call_source = "#[test] fn t() { score(); }\n";
    let call = call_source.find("score()").ok_or("missing call")?;
    for encoding in [
        PositionEncoding::Utf8CodeUnitOffsetFromLineStart,
        PositionEncoding::Utf16CodeUnitOffsetFromLineStart,
        PositionEncoding::Utf32CodeUnitOffsetFromLineStart,
    ] {
        for scenario in [0, 4, 2, 1, 3] {
            let duplicate = scenario != 0;
            let symbol = if scenario == 2 {
                "scip rust-analyzer cargo alpha 0.1.0 alpha/active/score."
            } else {
                "scip rust-analyzer cargo alpha 0.1.0 alpha/active/score()."
            };
            let owner = if scenario == 4 {
                "mod active { pub fn r#score() -> u32 { 7 } }\npub use active::score;\n"
            } else if scenario == 2 {
                "#[cfg(any())] mod inactive { pub fn score() -> u32 { 1 } }\nmod active { pub const score: fn() -> u32 = || 7; }\npub use active::score;\n"
            } else if scenario == 3 {
                "#[cfg(any())] mod inactive { pub fn score() -> u32 { 7 } } mod active { pub fn score() -> u32 { 7 } } pub use active::score;\n"
            } else if duplicate {
                "#[cfg(any())] mod inactive { pub fn r#score() -> u32 { 1 } }\nmod active { pub fn score() -> u32 { 7 } }\npub use active::score;\n"
            } else {
                "mod active { pub fn score() -> u32 { 7 } }\npub use active::score;\n"
            };
            let owner = format!("const LABEL: &str = \"🚀\"; {owner}");
            let owner = owner.as_str();
            let definition_line = usize::from(matches!(scenario, 1 | 2));
            let definition_text = owner
                .lines()
                .nth(definition_line)
                .ok_or("definition line")?;
            let definition_byte = definition_text
                .rfind(if scenario == 2 {
                    "score:"
                } else if scenario == 4 {
                    "r#score()"
                } else {
                    "score()"
                })
                .ok_or("definition")?;
            let prefix = &definition_text[..definition_byte];
            let definition_column = match encoding {
                PositionEncoding::Utf8CodeUnitOffsetFromLineStart => prefix.len(),
                PositionEncoding::Utf16CodeUnitOffsetFromLineStart => prefix.encode_utf16().count(),
                _ => prefix.chars().count(),
            };
            let name_len = if scenario == 4 { 7 } else { 5 };
            let index = Index {
                documents: vec![
                    Document {
                        relative_path: "owner.rs".into(),
                        position_encoding: encoding as i32,
                        occurrences: vec![Occurrence {
                            symbol: symbol.into(),
                            range: vec![
                                definition_line as i32,
                                definition_column as i32,
                                (definition_column + name_len) as i32,
                            ],
                            symbol_roles: SymbolRole::Definition as i32,
                            ..Occurrence::default()
                        }],
                        ..Document::default()
                    },
                    Document {
                        relative_path: "test.rs".into(),
                        position_encoding: encoding as i32,
                        occurrences: vec![Occurrence {
                            symbol: symbol.into(),
                            range: vec![0, call as i32, (call + 5) as i32],
                            ..Occurrence::default()
                        }],
                        ..Document::default()
                    },
                ],
                ..Index::default()
            };
            let bytes = index.encode_to_vec();
            let index_path = project.join("index.scip");
            let manifest_path = project.join("manifest.json");
            std::fs::write(&index_path, &bytes).map_err(|e| e.to_string())?;
            std::fs::write(project.join("owner.rs"), owner).map_err(|e| e.to_string())?;
            std::fs::write(project.join("test.rs"), call_source).map_err(|e| e.to_string())?;
            let manifest = serde_json::json!({"schema_version":"ripr-scip-admission-manifest-v1","index_sha256":format!("{:x}",Sha256::digest(&bytes)),"producer":{"name":"same-file-definition-regression","version":"1"},"project_root_relative":".","source_files":[
                {"relative_path":"owner.rs","source_sha256":format!("{:x}",Sha256::digest(owner.as_bytes()))},
                {"relative_path":"test.rs","source_sha256":format!("{:x}",Sha256::digest(call_source.as_bytes()))}
            ]});
            std::fs::write(&manifest_path, manifest.to_string()).map_err(|e| e.to_string())?;
            let mut consumed = ConsumedRustSources::default();
            consumed.record(Path::new("owner.rs"), Some(owner.as_bytes()));
            consumed.record(Path::new("test.rs"), Some(call_source.as_bytes()));
            let bindings = ScipReferenceBindings::from_admitted_index(
                &project,
                &index_path,
                &manifest_path,
                &consumed,
                [
                    (Path::new("owner.rs"), owner),
                    (Path::new("test.rs"), call_source),
                ],
            )
            .map_err(|e| e.reason())?;
            // The first function is inactive except in the unique-owner case.
            // Constant coordinates and same-line sibling functions cannot lend
            // this actual source owner their authority.
            assert_eq!(
                bindings.call_resolves_to_owner(
                    &project,
                    &project.join("test.rs"),
                    1,
                    call_source.trim_end(),
                    "score",
                    &project.join("owner.rs"),
                    "score",
                    function_span(owner, "score", 0)?,
                    1,
                ),
                matches!(scenario, 0 | 4),
                "definition scenario={scenario}"
            );
            if matches!(scenario, 1 | 3) {
                let inactive = function_span(owner, "score", 0)?;
                let actual = function_span(owner, "score", 1)?;
                assert_ne!(inactive, actual);
                assert!(
                    bindings.call_resolves_to_owner(
                        &project,
                        &project.join("test.rs"),
                        1,
                        call_source.trim_end(),
                        "score",
                        &project.join("owner.rs"),
                        "score",
                        actual,
                        1
                    ),
                    "actual active owner scenario={scenario}"
                );
            }
        }
    }
    std::fs::remove_dir_all(project).map_err(|e| e.to_string())?;
    Ok(())
}

#[test]
fn binding_authority_requires_matching_raw_source_capture() -> Result<(), String> {
    use crate::analysis::consumed_source::ConsumedRustSources;
    use sha2::{Digest, Sha256};
    let project = tempfile_dir("captured-source")?;
    let owner = "pub fn score() -> u32 { 1 }\n";
    let owner_range = function_span(owner, "score", 0)?;
    let old = "use beta::score;\n#[test] fn t() { score(); }\n";
    let current = old.replace("beta::score", "alpha::score");
    let call_line = old.lines().nth(1).ok_or("missing call line")?;
    assert_eq!(Some(call_line), current.lines().nth(1));
    let call = call_line.find("score()").ok_or("missing call")?;
    let symbol = "scip rust-analyzer cargo alpha 0.1.0 alpha/score().";
    let index = Index {
        documents: vec![
            Document {
                relative_path: "owner.rs".into(),
                position_encoding: PositionEncoding::Utf8CodeUnitOffsetFromLineStart as i32,
                occurrences: vec![Occurrence {
                    symbol: symbol.into(),
                    range: vec![0, 7, 12],
                    symbol_roles: SymbolRole::Definition as i32,
                    ..Occurrence::default()
                }],
                ..Document::default()
            },
            Document {
                relative_path: "test.rs".into(),
                position_encoding: PositionEncoding::Utf8CodeUnitOffsetFromLineStart as i32,
                occurrences: vec![Occurrence {
                    symbol: symbol.into(),
                    range: vec![1, call as i32, (call + 5) as i32],
                    ..Occurrence::default()
                }],
                ..Document::default()
            },
            // Broader valid SCIP input need not force unrelated captures.
            Document {
                relative_path: "unrelated.rs".into(),
                ..Document::default()
            },
        ],
        ..Index::default()
    };
    let mut stale = ConsumedRustSources::default();
    stale.record(Path::new("owner.rs"), Some(owner.as_bytes()));
    stale.record(Path::new("test.rs"), Some(old.as_bytes()));
    std::fs::write(project.join("owner.rs"), owner).map_err(|e| e.to_string())?;
    std::fs::write(project.join("test.rs"), &current).map_err(|e| e.to_string())?;
    std::fs::write(project.join("unrelated.rs"), "").map_err(|e| e.to_string())?;
    let bytes = index.encode_to_vec();
    let index_path = project.join("index.scip");
    let manifest_path = project.join("manifest.json");
    std::fs::write(&index_path, &bytes).map_err(|e| e.to_string())?;
    let manifest = serde_json::json!({
        "schema_version":"ripr-scip-admission-manifest-v1",
        "index_sha256":format!("{:x}",Sha256::digest(&bytes)),
        "producer":{"name":"capture-source-regression","version":"1"},
        "project_root_relative":".",
        "source_files":[
            {"relative_path":"owner.rs","source_sha256":format!("{:x}",Sha256::digest(owner.as_bytes()))},
            {"relative_path":"test.rs","source_sha256":format!("{:x}",Sha256::digest(current.as_bytes()))},
            {"relative_path":"unrelated.rs","source_sha256":format!("{:x}",Sha256::digest(b""))}
        ]
    });
    std::fs::write(&manifest_path, manifest.to_string()).map_err(|e| e.to_string())?;
    let retained_sources = [
        (Path::new("owner.rs"), owner),
        (Path::new("test.rs"), current.as_str()),
    ];
    let admit = |consumed: &ConsumedRustSources| {
        ScipReferenceBindings::from_admitted_index(
            &project,
            &index_path,
            &manifest_path,
            consumed,
            retained_sources,
        )
    };
    assert!(
        matches!(
            admit(&stale),
            Err(ScipAdmissionError::SourceDigestMismatch { .. })
        ),
        "new import cannot supply binding authority to an older source capture"
    );
    let mut matching = ConsumedRustSources::default();
    matching.record(Path::new("owner.rs"), Some(owner.as_bytes()));
    matching.record(Path::new("test.rs"), Some(current.as_bytes()));
    let bindings = admit(&matching).map_err(|e| e.reason())?;
    let resolves = |bindings: &ScipReferenceBindings| {
        bindings.call_resolves_to_owner(
            &project,
            &project.join("test.rs"),
            2,
            call_line,
            "score",
            &project.join("owner.rs"),
            "score",
            owner_range.clone(),
            1,
        )
    };
    assert!(
        resolves(&bindings),
        "matching capture keeps genuine binding despite unrelated broader document"
    );
    for missing in ["owner.rs", "test.rs"] {
        let mut partial = ConsumedRustSources::default();
        if missing != "owner.rs" {
            partial.record(Path::new("owner.rs"), Some(owner.as_bytes()));
        }
        if missing != "test.rs" {
            partial.record(Path::new("test.rs"), Some(current.as_bytes()));
        }
        assert!(
            !resolves(&admit(&partial).map_err(|e| e.reason())?),
            "uncaptured {missing} cannot contribute authority"
        );
    }
    let mut conflicting = matching.clone();
    conflicting.record(Path::new("test.rs"), Some(old.as_bytes()));
    assert!(
        admit(&conflicting).is_err(),
        "conflicting raw observations must refuse"
    );
    let mut unavailable = ConsumedRustSources::default();
    unavailable.record(Path::new("owner.rs"), Some(owner.as_bytes()));
    unavailable.record(Path::new("test.rs"), None);
    assert!(
        admit(&unavailable).is_err(),
        "failed capture is not an unrelated uncaptured document"
    );
    std::fs::write(project.join("test.rs"), old).map_err(|e| e.to_string())?;
    assert!(
        resolves(&bindings),
        "later mutation does not replace matching retained capture"
    );
    std::fs::remove_dir_all(project).map_err(|e| e.to_string())?;
    Ok(())
}

#[test]
fn normalized_coordinate_documents_cannot_supply_raw_scip_authority() -> Result<(), String> {
    use crate::analysis::consumed_source::ConsumedRustSources;
    use sha2::{Digest, Sha256};
    let project = tempfile_dir("coordinate-source")?;
    let owner = "pub fn f() -> u32 { 1 }\n";
    let owner_range = function_span(owner, "f", 0)?;
    let plain = "use beta::f; #[test] fn unrelated() { let (_, value) = (alpha::f, f()); assert_eq!(value, 7); }";
    let alpha = "scip rust-analyzer cargo alpha 0.1.0 alpha/f().";
    let beta = "scip rust-analyzer cargo beta 0.1.0 beta/f().";
    let index_path = project.join("index.scip");
    let manifest_path = project.join("manifest.json");
    std::fs::write(project.join("owner.rs"), owner).map_err(|e| e.to_string())?;
    for encoding in [
        PositionEncoding::Utf8CodeUnitOffsetFromLineStart,
        PositionEncoding::Utf16CodeUnitOffsetFromLineStart,
        PositionEncoding::Utf32CodeUnitOffsetFromLineStart,
    ] {
        for bom in [true, false] {
            let raw = format!("{}{plain}", if bom { "\u{feff}" } else { "" });
            let pointer = raw.find("alpha::f").ok_or("missing pointer")? + "alpha::".len();
            let call = raw.find(", f()").ok_or("missing call")? + 2;
            let column = |byte: usize| -> i32 {
                match encoding {
                    PositionEncoding::Utf8CodeUnitOffsetFromLineStart => byte as i32,
                    PositionEncoding::Utf16CodeUnitOffsetFromLineStart => {
                        raw[..byte].encode_utf16().count() as i32
                    }
                    _ => raw[..byte].chars().count() as i32,
                }
            };
            let mut index = Index {
                documents: vec![
                    Document {
                        relative_path: "owner.rs".into(),
                        position_encoding: PositionEncoding::Utf8CodeUnitOffsetFromLineStart as i32,
                        occurrences: vec![Occurrence {
                            symbol: alpha.into(),
                            range: vec![0, 7, 8],
                            symbol_roles: SymbolRole::Definition as i32,
                            ..Occurrence::default()
                        }],
                        ..Document::default()
                    },
                    Document {
                        relative_path: "test.rs".into(),
                        position_encoding: encoding as i32,
                        occurrences: vec![
                            Occurrence {
                                symbol: alpha.into(),
                                range: vec![0, column(pointer), column(pointer + 1)],
                                ..Occurrence::default()
                            },
                            Occurrence {
                                symbol: beta.into(),
                                range: vec![0, column(call), column(call + 1)],
                                ..Occurrence::default()
                            },
                        ],
                        ..Document::default()
                    },
                ],
                ..Index::default()
            };
            std::fs::write(project.join("test.rs"), &raw).map_err(|e| e.to_string())?;
            let mut consumed = ConsumedRustSources::default();
            consumed.record(Path::new("owner.rs"), Some(owner.as_bytes()));
            consumed.record(Path::new("test.rs"), Some(raw.as_bytes()));
            let admit = |index: &Index,
                         coordinate_owner: &str,
                         coordinate_test: &str|
             -> Result<ScipReferenceBindings, String> {
                let bytes = index.encode_to_vec();
                std::fs::write(&index_path, &bytes).map_err(|e| e.to_string())?;
                let manifest = serde_json::json!({"schema_version":"ripr-scip-admission-manifest-v1",
                    "index_sha256":format!("{:x}",Sha256::digest(&bytes)),
                    "producer":{"name":"coordinate-regression","version":"1"},"project_root_relative":".",
                    "source_files":[{"relative_path":"owner.rs","source_sha256":format!("{:x}",Sha256::digest(owner.as_bytes()))},
                        {"relative_path":"test.rs","source_sha256":format!("{:x}",Sha256::digest(raw.as_bytes()))}]});
                std::fs::write(&manifest_path, manifest.to_string()).map_err(|e| e.to_string())?;
                ScipReferenceBindings::from_admitted_index(
                    &project,
                    &index_path,
                    &manifest_path,
                    &consumed,
                    [
                        (Path::new("owner.rs"), coordinate_owner),
                        (Path::new("test.rs"), coordinate_test),
                    ],
                )
                .map_err(|e| e.reason())
            };
            let resolves = |bindings: &ScipReferenceBindings, line: &str| {
                bindings.call_resolves_to_owner(
                    &project,
                    &project.join("test.rs"),
                    1,
                    line,
                    "f",
                    &project.join("owner.rs"),
                    "f",
                    owner_range.clone(),
                    1,
                )
            };
            assert!(
                !resolves(&admit(&index, owner, plain)?, plain),
                "a pointer cannot supply a different call's identity; BOM={bom}, encoding={encoding:?}"
            );
            index.documents[1].occurrences[1].symbol = alpha.into();
            let matching = admit(&index, owner, &raw)?;
            assert!(
                resolves(&matching, &raw),
                "exact coordinate bytes preserve the actual-call positive"
            );
            if bom {
                assert!(
                    !resolves(&admit(&index, owner, plain)?, plain),
                    "normalized test document contributes no authority"
                );
            }
            assert!(
                !resolves(&admit(&index, &format!("\u{feff}{owner}"), &raw)?, &raw),
                "a mismatching definition document contributes no authority"
            );
            std::fs::write(project.join("test.rs"), "// later edit\n")
                .map_err(|e| e.to_string())?;
            assert!(
                resolves(&matching, &raw),
                "later live edits cannot replace matching retained coordinate bytes"
            );
        }
    }
    std::fs::remove_dir_all(project).map_err(|e| e.to_string())?;
    Ok(())
}

#[test]
fn captured_relative_keys_do_not_follow_live_filesystem_aliases() -> Result<(), String> {
    let project = tempfile_dir("captured-path-key")?;
    let bindings = ScipReferenceBindings::from_index(".", &Index::default());
    let file = project.join("owner.rs");
    assert_eq!(
        bindings.relative_path(&project, Path::new("owner.rs")),
        Some("owner.rs".into())
    );
    assert_eq!(
        bindings.relative_path(&project, &file),
        Some("owner.rs".into())
    );
    assert_eq!(
        bindings.relative_path(&project, Path::new("../outside.rs")),
        None
    );
    #[cfg(unix)]
    {
        use std::os::unix::{ffi::OsStringExt, fs::symlink};
        // A root whose canonical spelling differs from the caller's, as every
        // Windows root does, still keys an absolute file joined to it.
        let alias = project.with_extension("alias");
        symlink(&project, &alias).map_err(|e| e.to_string())?;
        for root in [&project, &alias] {
            assert_eq!(
                bindings.relative_path(&alias, &root.join("owner.rs")),
                Some("owner.rs".into()),
                "{root:?}"
            );
        }
        assert_eq!(
            bindings.relative_path(&alias, &alias.with_extension("other").join("owner.rs")),
            None
        );
        std::fs::remove_file(&alias).map_err(|e| e.to_string())?;
        assert_eq!(
            bindings.relative_path(&project, Path::new(r"nested\owner.rs")),
            None
        );
        let invalid = std::ffi::OsString::from_vec(vec![b'f', 0xff, b'.', b'r', b's']);
        assert_eq!(bindings.relative_path(&project, Path::new(&invalid)), None);
        std::fs::write(project.join("other.rs"), "pub fn score() {}\n")
            .map_err(|e| e.to_string())?;
        symlink(project.join("other.rs"), &file).map_err(|e| e.to_string())?;
        assert_eq!(
            bindings.relative_path(&project, &file),
            Some("owner.rs".into()),
            "a new live symlink cannot change captured document identity"
        );
    }
    std::fs::remove_dir_all(project).map_err(|e| e.to_string())?;
    Ok(())
}

/// Admission accepts `test.rs` and `./test.rs` as two documents of one file.
/// The two spellings share a binding key, so neither may answer for it.
#[test]
fn documents_that_share_one_normalized_path_supply_no_authority() -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let project = tempfile_dir("shared-key")?;
    let owner = "pub fn score() -> u32 { 1 }\n";
    let test = "#[test] fn t() { let s = \"🚀\"; score(); }\n";
    let owner_range = function_span(owner, "score", 0)?;
    let call = test.find("score()").ok_or("missing call")?;
    let utf16 = test[..call].encode_utf16().count();
    assert_ne!(call, utf16, "the two encodings must disagree on the column");
    let alpha = "scip rust-analyzer cargo alpha 0.1.0 alpha/score().";
    let beta = "scip rust-analyzer cargo beta 0.1.0 beta/score().";
    std::fs::write(project.join("owner.rs"), owner).map_err(|e| e.to_string())?;
    std::fs::write(project.join("test.rs"), test).map_err(|e| e.to_string())?;
    let mut consumed = crate::analysis::consumed_source::ConsumedRustSources::default();
    consumed.record(Path::new("owner.rs"), Some(owner.as_bytes()));
    consumed.record(Path::new("test.rs"), Some(test.as_bytes()));
    let definitions = |path: &str| Document {
        relative_path: path.into(),
        position_encoding: PositionEncoding::Utf8CodeUnitOffsetFromLineStart as i32,
        occurrences: vec![Occurrence {
            symbol: alpha.into(),
            range: vec![0, 7, 12],
            symbol_roles: SymbolRole::Definition as i32,
            ..Occurrence::default()
        }],
        ..Document::default()
    };
    let calls = |path: &str, symbol: &str, encoding: PositionEncoding, column: usize| Document {
        relative_path: path.into(),
        position_encoding: encoding as i32,
        occurrences: vec![Occurrence {
            symbol: symbol.into(),
            range: vec![0, column as i32, (column + 5) as i32],
            ..Occurrence::default()
        }],
        ..Document::default()
    };
    let resolves = |documents: Vec<Document>| -> Result<bool, String> {
        let sources = documents
            .iter()
            .map(|document| {
                let bytes = std::fs::read(project.join(&document.relative_path))
                    .map_err(|e| e.to_string())?;
                Ok(serde_json::json!({
                    "relative_path": document.relative_path,
                    "source_sha256": format!("{:x}", Sha256::digest(&bytes)),
                }))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let bytes = Index {
            documents,
            ..Index::default()
        }
        .encode_to_vec();
        let index_path = project.join("index.scip");
        let manifest_path = project.join("manifest.json");
        std::fs::write(&index_path, &bytes).map_err(|e| e.to_string())?;
        let manifest = serde_json::json!({
            "schema_version": "ripr-scip-admission-manifest-v1",
            "index_sha256": format!("{:x}", Sha256::digest(&bytes)),
            "producer": {"name": "shared-key-regression", "version": "1"},
            "project_root_relative": ".",
            "source_files": sources,
        });
        std::fs::write(&manifest_path, manifest.to_string()).map_err(|e| e.to_string())?;
        let bindings = ScipReferenceBindings::from_admitted_index(
            &project,
            &index_path,
            &manifest_path,
            &consumed,
            [(Path::new("owner.rs"), owner), (Path::new("test.rs"), test)],
        )
        .map_err(|error| error.reason())?;
        Ok(bindings.call_resolves_to_owner(
            &project,
            Path::new("test.rs"),
            1,
            test.trim_end(),
            "score",
            Path::new("owner.rs"),
            "score",
            owner_range.clone(),
            1,
        ))
    };
    let utf8_units = PositionEncoding::Utf8CodeUnitOffsetFromLineStart;
    let utf16_units = PositionEncoding::Utf16CodeUnitOffsetFromLineStart;
    for path in ["test.rs", "./test.rs"] {
        assert!(
            resolves(vec![
                definitions("owner.rs"),
                calls(path, alpha, utf8_units, call),
            ])?,
            "one document resolves under either spelling: {path}"
        );
    }
    let to_beta = calls("test.rs", beta, utf16_units, utf16);
    let to_alpha = calls("./test.rs", alpha, utf8_units, call);
    for pair in [
        [to_beta.clone(), to_alpha.clone()],
        [to_alpha.clone(), to_beta],
    ] {
        let mut documents = vec![definitions("owner.rs")];
        documents.extend(pair);
        assert!(
            !resolves(documents)?,
            "conflicting documents of one test file supply no call authority"
        );
    }
    assert!(
        !resolves(vec![
            definitions("owner.rs"),
            definitions("./owner.rs"),
            to_alpha,
        ])?,
        "two documents of the owner file supply no definition authority"
    );
    std::fs::remove_dir_all(project).map_err(|e| e.to_string())?;
    Ok(())
}

#[test]
fn callee_spans_and_document_positions_preserve_unicode_and_refuse_ambiguity() {
    let source = "let prefix = \"🚀\"; score();";
    let start = source.find("score");
    assert_eq!(
        unique_callee_span(source, "score"),
        start.map(|start| (start, start + 5))
    );
    assert_eq!(
        unique_callee_span("alpha::score(); beta::score();", "score"),
        None
    );
    for ambiguous in [
        "alpha::score(3); beta::score::<u32>(3);",
        "beta::score::<u32>(3); alpha::score(3);",
        "alpha::score(3); beta::score :: <u32>(3);",
    ] {
        assert_eq!(unique_callee_span(ambiguous, "score"), None, "{ambiguous}");
    }
    assert_eq!(
        unique_callee_span("beta::score::<u32>(3);", "score"),
        Some((6, 11))
    );
    assert_eq!(
        unique_callee_span("alpha::score(score::MAX);", "score"),
        Some((7, 12)),
        "a module path of the same name is not a call"
    );
    assert_eq!(
        unique_callee_span("let keep = alpha::score;", "score"),
        None
    );
    assert_eq!(
        unique_callee_span("assert_eq!(some_score(), 1);", "score"),
        None
    );
    assert_eq!(
        unique_callee_span("let s = \"score()\"; score();", "score"),
        Some((19, 24))
    );
    for (encoding, column) in [
        (PositionEncoding::Utf8CodeUnitOffsetFromLineStart, 4),
        (PositionEncoding::Utf16CodeUnitOffsetFromLineStart, 2),
        (PositionEncoding::Utf32CodeUnitOffsetFromLineStart, 1),
    ] {
        assert_eq!(
            character_to_byte("🚀score", column, encoding as i32),
            Some(4)
        );
    }
    assert_eq!(
        character_to_byte(
            "🚀score",
            1,
            PositionEncoding::Utf16CodeUnitOffsetFromLineStart as i32
        ),
        None
    );
    assert_eq!(
        character_to_byte(
            "score",
            0,
            PositionEncoding::UnspecifiedPositionEncoding as i32
        ),
        None
    );
}

/// Review 4869234987: the definition pass builds one line table per document
/// and converts every occurrence against it, with the encodings and line
/// terminators the per-occurrence scan read.
#[test]
fn definitions_share_one_line_table_per_document() -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let project = tempfile_dir("line-table")?;
    let source = "/* 🚀 */ pub fn a() {}\r\n/* é */ pub fn b() {}\n/* 🚀🚀 */ pub fn c() {}";
    let names = ["a", "b", "c"];
    for (encoding, units) in [
        (
            PositionEncoding::Utf8CodeUnitOffsetFromLineStart,
            (|text: &str| text.len()) as fn(&str) -> usize,
        ),
        (
            PositionEncoding::Utf16CodeUnitOffsetFromLineStart,
            |text: &str| text.encode_utf16().count(),
        ),
        (
            PositionEncoding::Utf32CodeUnitOffsetFromLineStart,
            |text: &str| text.chars().count(),
        ),
    ] {
        let mut expected = Vec::new();
        let occurrences = source
            .lines()
            .zip(names)
            .enumerate()
            .map(|(line, (text, name))| {
                let byte = text.find(&format!("{name}()")).ok_or("definition")?;
                let start = units(&text[..byte]) as i32;
                let line_start = source.find(text).ok_or("line")?;
                let keyword = line_start + text.find("fn ").ok_or("keyword")?;
                expected.push((
                    "owner.rs".to_string(),
                    name.to_string(),
                    keyword,
                    line_start + text.len(),
                ));
                Ok(Occurrence {
                    symbol: format!("scip rust-analyzer cargo alpha 0.1.0 alpha/{name}()."),
                    range: vec![line as i32, start, start + 1],
                    symbol_roles: SymbolRole::Definition as i32,
                    ..Occurrence::default()
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let index = Index {
            documents: vec![Document {
                relative_path: "owner.rs".into(),
                position_encoding: encoding as i32,
                occurrences,
                ..Document::default()
            }],
            ..Index::default()
        };
        let bytes = index.encode_to_vec();
        let index_path = project.join("index.scip");
        let manifest_path = project.join("manifest.json");
        std::fs::write(project.join("owner.rs"), source).map_err(|e| e.to_string())?;
        std::fs::write(&index_path, &bytes).map_err(|e| e.to_string())?;
        let manifest = serde_json::json!({
            "schema_version":"ripr-scip-admission-manifest-v1",
            "index_sha256":format!("{:x}",Sha256::digest(&bytes)),
            "producer":{"name":"synthetic-line-table","version":"1"},
            "project_root_relative":".",
            "source_files":[{"relative_path":"owner.rs","source_sha256":format!("{:x}",Sha256::digest(source.as_bytes()))}]
        });
        std::fs::write(&manifest_path, manifest.to_string()).map_err(|e| e.to_string())?;
        let mut consumed = crate::analysis::consumed_source::ConsumedRustSources::default();
        consumed.record(Path::new("owner.rs"), Some(source.as_bytes()));
        let snapshot =
            admit_scip_snapshot(&project, &index_path, &manifest_path).map_err(|e| e.reason())?;
        let before = SOURCE_LINE_TABLES_BUILT.with(std::cell::Cell::get);
        let bindings = ScipReferenceBindings::from_admitted_snapshot(
            snapshot,
            &consumed,
            [(Path::new("owner.rs"), source)],
        )
        .map_err(|error| error.reason())?;
        assert_eq!(
            SOURCE_LINE_TABLES_BUILT.with(std::cell::Cell::get) - before,
            1,
            "three definitions in one document share one line table; {encoding:?}"
        );
        assert_eq!(
            bindings
                .owner_definition_symbols
                .keys()
                .cloned()
                .collect::<Vec<_>>(),
            expected,
            "every definition binds its own function span; {encoding:?}"
        );
    }
    std::fs::remove_dir_all(project).map_err(|e| e.to_string())?;
    Ok(())
}

/// The line table splits a source exactly as `str::lines` does and refuses
/// what the per-occurrence scan refused.
#[test]
fn source_lines_follow_str_lines_and_refuse_out_of_range_positions() {
    let utf8 = PositionEncoding::Utf8CodeUnitOffsetFromLineStart as i32;
    for source in [
        "",
        "one",
        "one\n",
        "one\r\ntwo\n\nfour\r",
        "é\r\n🚀 x\ny\r\r\nz",
        "\n\r\n",
    ] {
        let table = SourceLines::new(source);
        let lines = source.lines().collect::<Vec<_>>();
        assert_eq!(
            table
                .lines
                .iter()
                .map(|(_, text)| *text)
                .collect::<Vec<_>>(),
            lines,
            "{source:?}"
        );
        for (line, (offset, text)) in table.lines.iter().enumerate() {
            assert_eq!(&source[*offset..*offset + text.len()], *text, "{source:?}");
            let whole = Occurrence {
                range: vec![line as i32, 0, text.len() as i32],
                ..Occurrence::default()
            };
            assert_eq!(
                table.occurrence_range(&whole, utf8),
                Some((*offset, *offset + text.len())),
                "{source:?} line {line}"
            );
        }
        let past = Occurrence {
            range: vec![lines.len() as i32, 0, 0],
            ..Occurrence::default()
        };
        assert_eq!(table.occurrence_range(&past, utf8), None, "{source:?}");
    }
    let table = SourceLines::new("ab\ncd\n");
    for range in [vec![0, 0, 1, 1], vec![0, 1, 3], vec![-1, 0, 1], vec![0, 0]] {
        let occurrence = Occurrence {
            range: range.clone(),
            ..Occurrence::default()
        };
        assert_eq!(table.occurrence_range(&occurrence, utf8), None, "{range:?}");
    }
    let same_line = Occurrence {
        range: vec![1, 0, 1, 2],
        ..Occurrence::default()
    };
    assert_eq!(table.occurrence_range(&same_line, utf8), Some((3, 5)));
}

fn tempfile_dir(label: &str) -> Result<std::path::PathBuf, String> {
    use std::time::{SystemTime, UNIX_EPOCH};
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("ripr-scip-bindings-{label}-{stamp}"));
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    Ok(dir)
}
