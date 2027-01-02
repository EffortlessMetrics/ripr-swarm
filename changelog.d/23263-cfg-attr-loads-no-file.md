<!-- section: Fixed -->
- Rust: in a workspace of more than about a thousand files, an attribute such as `#[cfg_attr(ci, serial)]` no longer makes the macros of an unread test crate count against the tests of every package. (#23263)
