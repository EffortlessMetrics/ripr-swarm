<!-- section: Fixed -->
- The VS Code status bar no longer stays on "unsaved changes" after an edit is
  undone or reverted. After a save it says "changes checked" instead of "spots
  deferred", and "nothing to check" when the branch changes no file ripr reads
  (#21392).
- Routine editor notices (a file with unsaved edits, a file on a branch with no
  changes, a deleted or renamed file, a running analysis) are now hints, so
  they no longer fill the VS Code Problems list (#21392).
