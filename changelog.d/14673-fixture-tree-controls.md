<!-- section: Internal / CI -->
- The VS Code fixture producer test now forces a Linux procfs read after a
  descendant exits and checks that killing only the parent leaves a live
  descendant holding the output pipe (#14673).
