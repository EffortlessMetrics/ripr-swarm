<!-- section: Fixed -->
- Rust boundary-literal credit: a `?` on an alias of an always-`Err` value (`let r = Err(..); let s = r; s?;`) now ends the test run like a `?` on the bound value itself, so the assertions after it no longer earn credit (#19988).
