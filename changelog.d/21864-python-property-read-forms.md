<!-- section: Fixed -->

Python property-read credit now treats parametrized constructor arguments, module-qualified `m.Box(...)` construction (including import aliases), and literal instance fixtures like the direct `Box(12).room == <literal>` control, and property `decorator_indirection` advice no longer tells readers to call the undecorated getter when the receiver cannot be resolved (#21864).