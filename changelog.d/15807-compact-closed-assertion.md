<!-- section: Fixed -->
- Rust review guidance no longer treats an unconditional comparison of an unrelated pure function on literal input as an observation of a predicate or return value that the same test only calls (#15807).
- Rust working-set review now withholds an unrelated closed comparison in a reaching test when canonical Check cannot establish that the guarded assertion executes (#15807).
