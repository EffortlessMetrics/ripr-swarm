<!-- section: Fixed -->

- Rust match-arm selection: when a test file is declared under two inline parents and one declaration can never be in a test build, such as one behind `#[cfg(any())]`, RIPR now reads the test's names from the other parent instead of treating the pair as ambiguous (#20074).
