use super::reads_the_same_members;

#[test]
fn a_changed_member_read_is_not_the_same_arguments() {
    for (old, new, same) in [
        ("'a', 1", "'a', 2", true),
        ("'a', u.city", "'b', u.city", true),
        ("a[0], 1.5", "a[0], 2.5", true),
        ("u.address?.city", "u.address.city", false),
        ("u.a.b", "u.a.c", false),
        ("u['a']", "u['b']", false),
        ("a[0]", "a[1]", false),
        ("s.length", "s", false),
        ("a && u.b.c", "d && u.b.c", false),
    ] {
        assert_eq!(reads_the_same_members(old, new), same, "{old} -> {new}");
    }
}
