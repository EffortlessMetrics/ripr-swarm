<!-- section: Fixed -->
- `ripr agent stub` no longer writes a boundary limit that only an import inside the function names, such as `use core::u32::MAX as LIMIT;`. The generated test could not see the name and did not compile. The input is now a labelled `todo!()` (#20721).
