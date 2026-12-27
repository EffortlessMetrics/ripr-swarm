use crate::{Comparator, Version};

pub(crate) fn matches_req(comparators: &[Comparator], ver: &Version) -> bool {
    for cmp in comparators {
        if !matches_impl(cmp, ver) {
            return false;
        }
    }
    true
}

fn matches_impl(cmp: &Comparator, ver: &Version) -> bool {
    matches_caret(cmp, ver)
}

fn matches_caret(cmp: &Comparator, ver: &Version) -> bool {
    ver.major >= cmp.major + 1
}
