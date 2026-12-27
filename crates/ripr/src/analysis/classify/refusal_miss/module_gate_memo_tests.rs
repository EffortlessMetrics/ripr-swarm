#![cfg(not(ripr_lib_test_skip = "analysis::classify::refusal_miss"))]
use super::{RefusalMemo, module_edge_gate};
use crate::analysis::facts::{FileFacts, SourceRoleProvenanceEdge, SourceRoleProvenanceEdgeKind};
use crate::analysis::rust_index::RustIndex;
use std::path::PathBuf;

fn edge(declaration: &str) -> SourceRoleProvenanceEdge {
    SourceRoleProvenanceEdge {
        kind: SourceRoleProvenanceEdgeKind::Module,
        parent: PathBuf::from("lib.rs"),
        child: PathBuf::from("child.rs"),
        declaration: declaration.to_string(),
        line: 1,
        requires_test: false,
        block_level: false,
    }
}

#[test]
fn same_line_sibling_modules_do_not_share_a_memoized_gate() {
    let source = "#[cfg(feature = \"v4\")] mod v4; mod helpers;\n";
    let mut index = RustIndex::default();
    index.insert_file_only(
        PathBuf::from("lib.rs"),
        FileFacts {
            path: PathBuf::from("lib.rs"),
            source: source.into(),
            ..FileFacts::default()
        },
    );
    let memo = RefusalMemo::default();
    // Gated sibling first, so a line-only key would poison the second.
    assert_eq!(
        module_edge_gate(&index, &memo, &edge("mod v4;")),
        Some(true)
    );
    assert_eq!(
        module_edge_gate(&index, &memo, &edge("mod helpers;")),
        Some(false)
    );
}
