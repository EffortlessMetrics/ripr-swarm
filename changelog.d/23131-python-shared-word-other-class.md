<!-- section: Fixed -->
- Python: a changed condition no longer reads `exposed` because an assertion happens to share a word with it: a local of the changed function is not something a test reads, and a test of another class that has a method of the same name says nothing about the changed class. (#23131)
