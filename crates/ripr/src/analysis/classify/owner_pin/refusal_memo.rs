//! Run-scoped answers of the shared assertion admission.
//!
//! The admission reads the test, the assertion and the index, never the probe
//! or its owner. A probe asks it for every assertion of every related test,
//! more than once each, and the probes of one owner relate to the same tests,
//! so a large code move asked the same question for every changed line
//! (#19968).

use super::AssertionRefusal;
use crate::analysis::facts::{OracleFact, RustIndex, TestSummary};
use crate::analysis::sync_memo::SyncMemo;
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

/// A test's slot in the index, its assertion's position in the test, and
/// whether the bounded `matches!` reading was asked for.
type RefusalKey = (usize, usize, bool);

#[derive(Clone, Debug, Default)]
pub(super) struct RefusalMemo {
    /// The index the memo was first queried with. A query against another
    /// index is never cached, so a key can only name one assertion.
    index_identity: OnceLock<(usize, usize, u64)>,
    by_assertion: SyncMemo<BTreeMap<RefusalKey, Arc<Option<AssertionRefusal>>>>,
}

impl RefusalMemo {
    /// `read()`, computed once per assertion of an indexed test. A test or
    /// assertion that is not an element of the index (a view with calls or
    /// assertions removed, a borrowed helper row) is read fresh every time.
    pub(super) fn get_or_read(
        &self,
        test: &TestSummary,
        assertion: &OracleFact,
        index: &RustIndex,
        matches_context: bool,
        read: impl FnOnce() -> Option<AssertionRefusal>,
    ) -> Option<AssertionRefusal> {
        let Some(key) = self.key(test, assertion, index, matches_context) else {
            return read();
        };
        self.by_assertion.get_or_build(&key, read).as_ref().clone()
    }

    fn key(
        &self,
        test: &TestSummary,
        assertion: &OracleFact,
        index: &RustIndex,
        matches_context: bool,
    ) -> Option<RefusalKey> {
        let position = test
            .assertions
            .iter()
            .position(|held| std::ptr::eq(held, assertion))?;
        let identity = index.storage_identity();
        if *self.index_identity.get_or_init(|| identity) != identity {
            return None;
        }
        Some((index.test_slot(test)?, position, matches_context))
    }
}

#[cfg(test)]
mod tests;
