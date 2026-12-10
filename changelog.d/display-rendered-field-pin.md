<!-- section: Fixed -->
- Static exposure: an exact `to_string()` or `format!("{}")` assertion on a value built by the changed constructor now credits a changed integer field when the type's one standard `Display` impl unconditionally prints `self.<field>`, instead of reporting "no assertion pins" a test that already fails on the edit (#18826).
