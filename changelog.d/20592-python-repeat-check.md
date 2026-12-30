<!-- section: Changed -->
- `ripr check` on a large Python project with a big changed file does less repeated work: a changed file's functions, a re-exported class's methods and a module's imported names now share one read of each file (#20592).
