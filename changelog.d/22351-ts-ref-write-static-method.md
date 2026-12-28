<!-- section: Fixed -->
- TypeScript: a changed write to a Vue ref inside a static method no longer reads `exposed` when no test reads the ref after the write, as for a plain function. The same now holds when the edit makes the write read its own ref, such as `open.value = false` changed to `open.value = !open.value` (#22351).
