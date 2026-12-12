<!-- section: Fixed -->
- `ripr check` parses each Cargo manifest text once per run instead of once per indexed file, which cut about a fifth of the run time on workspaces with a large root manifest such as bevy (#17444).
