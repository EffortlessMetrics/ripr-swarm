<!-- section: Fixed -->
- Rust: a test helper that declares a small `fn` of its own, such as one that formats its failure message, no longer hides its call of the changed function ("No test is seen calling ..."). The helper's call and its assertion are related to the test again (#20607).
