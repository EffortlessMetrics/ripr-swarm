//! File-scoped lists shared across many owners or tests of one module (#20762).

use std::ops::Deref;
use std::sync::Arc;

/// One `Arc` backing every owner of a file that carries the same import list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SharedList<T>(Arc<Vec<T>>);

impl<T> Default for SharedList<T> {
    fn default() -> Self {
        Self(Arc::new(Vec::new()))
    }
}

impl<T: serde::Serialize> serde::Serialize for SharedList<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.as_slice().serialize(serializer)
    }
}

impl<'de, T: serde::Deserialize<'de>> serde::Deserialize<'de> for SharedList<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Vec::<T>::deserialize(deserializer).map(|items| Self(Arc::new(items)))
    }
}

impl<T> SharedList<T> {
    pub(super) fn from_vec(items: Vec<T>) -> Self {
        Self(Arc::new(items))
    }
}

impl<T: Clone> SharedList<T> {
    pub(super) fn to_vec(&self) -> Vec<T> {
        self.0.as_ref().clone()
    }

    /// Whether two handles name the same allocation.
    #[cfg(test)]
    pub(super) fn same_allocation(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    fn share_with(&mut self, previous: &Self)
    where
        T: PartialEq,
    {
        if !Arc::ptr_eq(&self.0, &previous.0) && self.0.as_slice() == previous.0.as_slice() {
            self.0 = Arc::clone(&previous.0);
        }
    }
}

impl<T: Clone> From<Vec<T>> for SharedList<T> {
    fn from(items: Vec<T>) -> Self {
        Self::from_vec(items)
    }
}

impl<T: Clone> From<&[T]> for SharedList<T> {
    fn from(slice: &[T]) -> Self {
        Self::from_vec(slice.to_vec())
    }
}

impl<T> Deref for SharedList<T> {
    type Target = [T];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T: PartialEq> PartialEq<Vec<T>> for SharedList<T> {
    fn eq(&self, other: &Vec<T>) -> bool {
        self.0.as_slice() == other.as_slice()
    }
}

impl<'a, T> IntoIterator for &'a SharedList<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

/// Restore import-list sharing after building or decoding owners one at a time.
pub(super) fn reshare_owner_imports(owners: &mut [super::PythonOwner]) {
    let mut previous: Option<SharedList<super::PythonImport>> = None;
    for owner in owners {
        if let Some(previous) = &previous {
            owner.imports.share_with(previous);
        }
        previous = Some(owner.imports.clone());
    }
}
