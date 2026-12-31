<!-- section: Fixed -->
- Rust: a macro that declares an item under a name it is given (`struct $name`, `fn $name`) no longer costs every method of the workspace its credit. Only names that stand in a macro call are in doubt (#23414)
