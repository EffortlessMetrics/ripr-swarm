<!-- section: Fixed -->
- `ripr repair` writes an attempt's before commitment ahead of its `attempt.json`, so a repair stopped between the two writes (Ctrl-C, a cancelled CI job) no longer leaves a row that made every later `ripr continue` exit 2. A row that is still invalid for another reason is now named with the directory to remove and the command to rerun (#20775).
