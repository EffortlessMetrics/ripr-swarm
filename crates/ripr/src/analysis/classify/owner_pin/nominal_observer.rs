//! Index-owned nominal dispatch and enum equality decisions. These do not
//! identify an assertion, receiver, field or getter body by themselves.
use super::*;

type Generation = (usize, usize, u64);

#[derive(Clone, Eq, PartialEq, Ord, PartialOrd)]
enum Decision {
    Dispatch {
        id: String,
        file: PathBuf,
        name: String,
        start: usize,
        end: usize,
        self_type: String,
        body: crate::analysis::facts::SourceText,
    },
    EnumEquality {
        qualifier: String,
        package_names: BTreeSet<String>,
    },
}

/// Owned by CallIdentityMemos. A clone starts empty; file changes clear it.
/// Generation also catches flat fact mutation and test-only source mutation.
#[derive(Default)]
pub(in crate::analysis::classify) struct NominalObserverMemo {
    generation: Option<Generation>,
    decisions: BTreeMap<Decision, bool>,
}

fn verdict(index: &RustIndex, key: Decision, compute: impl FnOnce() -> bool) -> bool {
    // Warm hits must retain both captured universes in the diagnostic read
    // trace. This is not a sealed dependency ledger or a cross-index cache.
    use crate::analysis::probe_read_trace::{Universe, universe};
    universe(Universe::Files);
    universe(Universe::Functions);
    let generation = index.storage_identity();
    if generation.2 == u64::MAX {
        return compute();
    }
    let memo = &index.call_identity_memos.nominal_observers;
    {
        let mut memo = memo.borrow_mut();
        if memo.generation != Some(generation) {
            *memo = NominalObserverMemo {
                generation: Some(generation),
                ..Default::default()
            };
        }
        if let Some(answer) = memo.decisions.get(&key) {
            return *answer;
        }
    }
    // No guard survives a source read or another authority's computation.
    // Concurrent cold misses can compute twice; sequential hits do no scans.
    let answer = compute();
    let mut memo = memo.borrow_mut();
    if memo.generation == Some(generation) {
        memo.decisions.insert(key, answer);
    }
    answer
}

#[cfg(test)]
thread_local! {
    static COMPUTATIONS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

pub(super) fn dispatch(owner: &FunctionSummary, index: &RustIndex) -> bool {
    let FunctionContainer::Inherent { self_ty } = &owner.item.container else {
        return false;
    };
    let key = Decision::Dispatch {
        id: owner.id.0.clone(),
        file: owner.file.clone(),
        name: owner.name.clone(),
        start: owner.start_line,
        end: owner.end_line,
        self_type: self_ty.clone(),
        body: owner.body.clone(),
    };
    verdict(index, key, || dispatch_uncached(owner, index))
}

fn dispatch_uncached(owner: &FunctionSummary, index: &RustIndex) -> bool {
    #[cfg(test)]
    COMPUTATIONS.with(|count| {
        let (dispatch, equality) = count.get();
        count.set((dispatch + 1, equality));
    });
    !other_definition_competes(owner, index, CallKind::Method, None, false)
}

pub(super) fn enum_equality(qualifier: &str, index: &RustIndex) -> bool {
    let key = Decision::EnumEquality {
        qualifier: qualifier.to_string(),
        package_names: index.package_names.clone(),
    };
    verdict(index, key, || enum_equality_uncached(qualifier, index))
}

fn enum_equality_uncached(qualifier: &str, index: &RustIndex) -> bool {
    #[cfg(test)]
    COMPUTATIONS.with(|count| {
        let (dispatch, equality) = count.get();
        count.set((dispatch, equality + 1));
    });
    derived_equality(qualifier, index).is_some_and(|(facts, declaring)| {
        facts.fields.iter().all(|field| {
            !field.has_attributes && type_compares_by_value(&field.ty, declaring, index, 0)
        })
    })
}

#[cfg(test)]
mod tests;
