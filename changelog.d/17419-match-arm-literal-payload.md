<!-- section: Fixed -->
- A Rust match arm whose pattern holds a literal payload, such as `Some(0) =>`, is now confirmed by an exact test that calls the owner with that same literal (`f(Some(0))`), so its findings no longer stay `weakly_exposed` with a test-gap headline. An input with another literal reads as selecting a different arm (#17419).
