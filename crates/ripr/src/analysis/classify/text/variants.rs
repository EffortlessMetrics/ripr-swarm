pub(in crate::analysis) fn enum_variant_values(text: &str) -> Vec<String> {
    let mut values = Vec::new();
    for token in
        text.split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == ':'))
    {
        if !token.contains("::") {
            continue;
        }
        let Some(last) = token.rsplit("::").next() else {
            continue;
        };
        if last
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_uppercase())
        {
            values.push(token.to_string());
        }
    }
    values.sort();
    values.dedup();
    values
}

/// Primitive types: a path segment naming one of them can only qualify an
/// associated constant or function (`u64::MAX`), never an enum variant.
const PRIMITIVE_TYPE_NAMES: &[&str] = &[
    "bool", "char", "str", "f32", "f64", "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16",
    "u32", "u64", "u128", "usize",
];

/// Whether a path token collected by [`enum_variant_values`] is, by syntax
/// alone, a constant rather than an enum variant (#5357).
///
/// The evidence is the path's own spelling. A token answers `true` only when
/// its last segment is SCREAMING_CASE (no lowercase letter) and one of these
/// also holds:
///
/// - the qualifying segment is a primitive type (`u64::MAX`): primitives have
///   no variants;
/// - the qualifying segment starts lowercase (`crate::KIB`, `limits::MAX`): a
///   module path names an item, while a variant is named through its
///   CamelCase enum.
///
/// `Kind::ON`, `Grade::A` or `Limits::MAX_LEN` stay variants: an all-caps
/// name under a CamelCase type is legal for both a variant and an associated
/// constant (a `MAX_LEN` variant only draws a naming lint warning), so the
/// label keeps its prior meaning there instead of guessing.
pub(in crate::analysis) fn path_value_is_constant(path: &str) -> bool {
    let mut segments = path.rsplit("::");
    let Some(last) = segments.next() else {
        return false;
    };
    let Some(qualifier) = segments.next() else {
        return false;
    };
    let screaming = last.chars().any(|ch| ch.is_ascii_uppercase())
        && !last.chars().any(|ch| ch.is_ascii_lowercase());
    if !screaming {
        return false;
    }
    PRIMITIVE_TYPE_NAMES.contains(&qualifier)
        || qualifier
            .chars()
            .next()
            .is_some_and(crate::analysis::starts_value_name)
}

#[cfg(test)]
mod tests;

/// #15274: `Enum::Variant` as exactly two plain identifier segments
/// (surrounding whitespace aside), with no `Self`, `self`, `super` or
/// `crate` qualifier. Whether it names a unit variant is the caller's
/// question.
pub(in crate::analysis) fn plain_enum_variant_path(text: &str) -> Option<(&str, &str)> {
    let (owner, variant) = text.trim().split_once("::")?;
    let plain = |segment: &str| {
        segment.starts_with(char::is_alphabetic)
            && segment
                .chars()
                .all(|ch| crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_')
    };
    (plain(owner) && plain(variant) && !["Self", "self", "super", "crate"].contains(&owner))
        .then_some((owner, variant))
}
