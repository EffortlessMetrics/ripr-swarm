<!-- section: Fixed -->
- `ripr continue` and the `ripr agent` commands that read a repair attempt or an agent report no longer wait forever when one of those files is a named pipe. They now refuse the file and say that it is not a regular file (#17514).
