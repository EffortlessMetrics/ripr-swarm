//! #8664: the rebound-integer answer is memoized per owner. Two owners that
//! start on the same line must keep their own answers in either query order,
//! and a file that rebinds nothing answers no without a body search.

use super::*;

const REBINDS: &str = "src/rebinds.rs";
const PLAIN: &str = "src/plain.rs";
const REBINDS_SRC: &str = "type u32 = u8;\n\
pub fn wide(x: u32) -> u32 { x } pub fn narrow(x: u16) -> u16 { x }\n\
pub fn later(x: u32) -> u32 {\n    x + 1\n}\n";
const PLAIN_SRC: &str = "pub fn wide(x: u32) -> u32 {\n    x\n}\n";

fn fixture() -> RustIndex {
    let mut index = RustIndex::default();
    for (path, source) in [(REBINDS, REBINDS_SRC), (PLAIN, PLAIN_SRC)] {
        let facts = summarize_file(PathBuf::from(path), source.to_string());
        let functions = facts.functions.clone();
        index.insert_file_only(PathBuf::from(path), facts);
        index.extend_functions(functions);
    }
    index
}

fn owner<'a>(index: &'a RustIndex, file: &str, name: &str) -> Result<&'a FunctionSummary, String> {
    index
        .functions()
        .iter()
        .find(|function| function.file == Path::new(file) && function.name == name)
        .ok_or_else(|| format!("{file}::{name} must be indexed"))
}

#[test]
fn rebound_integer_answer_is_kept_per_owner_on_a_shared_start_line() -> Result<(), String> {
    for narrow_first in [false, true] {
        let index = fixture();
        let wide = owner(&index, REBINDS, "wide")?;
        let narrow = owner(&index, REBINDS, "narrow")?;
        assert_eq!(
            wide.start_line, narrow.start_line,
            "the two owners must share a start line for the memo key to matter"
        );
        let order = if narrow_first {
            [(narrow, false), (wide, true)]
        } else {
            [(wide, true), (narrow, false)]
        };
        // Ask twice: the second pass reads the memo.
        for _ in 0..2 {
            for (function, expected) in order {
                assert_eq!(
                    owner_uses_rebound_integer_name(function, &index),
                    expected,
                    "{} (narrow first: {narrow_first})",
                    function.name
                );
            }
        }
        assert!(owner_uses_rebound_integer_name(
            owner(&index, REBINDS, "later")?,
            &index
        ));
        assert!(!owner_uses_rebound_integer_name(
            owner(&index, PLAIN, "wide")?,
            &index
        ));
    }
    Ok(())
}
