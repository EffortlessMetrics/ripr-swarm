<!-- section: Fixed -->
- A strong Rust oracle linked to the changed function only by sharing its test file or module no longer reads `exposed` unless that test calls something that may run the function; identity, strength and confirmation must come from the same assertion (#12010).
