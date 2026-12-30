<!-- section: Fixed -->
- Rust: a test that stores the result in a local named like the changed function (`let total = total(..);`) now reads like the same test with any other local name. The call in the initializer still names the function, because the local is in scope only after the statement's `;`. A closure bound to that name and called after the `;` keeps its earlier reading (#20199).
