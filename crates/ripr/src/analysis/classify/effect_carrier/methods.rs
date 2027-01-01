//! Borrowed method definitions for one immutable analysis index.
use super::{FunctionContainer, FunctionSummary, RustIndex, container_self_type};
use std::collections::BTreeMap;

type Definitions<'a> = BTreeMap<&'a str, Vec<&'a FunctionSummary>>;

pub(super) fn is_method_candidate(function: &FunctionSummary) -> bool {
    function.item.has_self_param
        || matches!(
            function.item.container,
            FunctionContainer::Unknown | FunctionContainer::Trait { .. }
        )
}

#[cfg(test)]
std::thread_local! {
    pub(super) static COLLECTIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Default)]
pub(super) struct MethodCensus<'a> {
    by_type: BTreeMap<&'a str, Definitions<'a>>,
    totals: BTreeMap<&'a str, usize>,
}

impl<'a> MethodCensus<'a> {
    pub(super) fn collect(index: &'a RustIndex) -> Self {
        #[cfg(test)]
        COLLECTIONS.with(|count| count.set(count.get() + 1));
        let mut census = Self::default();
        for function in index.functions().iter().filter(|f| is_method_candidate(f)) {
            let name = function.name.as_str();
            *census.totals.entry(name).or_default() += 1;
            if function.item.has_self_param
                && let Some(self_ty) = container_self_type(&function.item.container)
            {
                census
                    .by_type
                    .entry(self_ty)
                    .or_default()
                    .entry(name)
                    .or_default()
                    .push(function);
            }
        }
        census
    }

    pub(super) fn for_type(&self, self_ty: &str) -> SelfTypeMethods<'_> {
        static EMPTY: Definitions<'static> = BTreeMap::new();
        SelfTypeMethods {
            by_name: self.by_type.get(self_ty).unwrap_or(&EMPTY),
            totals: &self.totals,
        }
    }
}

pub(super) struct SelfTypeMethods<'a> {
    pub(super) by_name: &'a Definitions<'a>,
    totals: &'a BTreeMap<&'a str, usize>,
}

impl<'a> SelfTypeMethods<'a> {
    /// The old per-receiver scan contested a name if any candidate was
    /// outside its own definitions. Compare counts to avoid materializing
    /// the complement of each receiver's method set.
    pub(super) fn is_contested(&self, name: &str) -> bool {
        self.totals.get(name).copied() != self.by_name.get(name).map(Vec::len)
    }

    pub(super) fn resolve(&self, name: &str) -> Option<&'a FunctionSummary> {
        if self.is_contested(name) {
            return None;
        }
        match self.by_name.get(name).map(Vec::as_slice) {
            Some([only]) => Some(*only),
            _ => None,
        }
    }
}
