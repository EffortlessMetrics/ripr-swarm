<!-- section: Fixed -->
- TypeScript: reach through an exported class is no longer lost in two
  cases. A method that calls a module helper of the same name now reaches
  it, and a fabricated spy on the class name or `default` of another file
  the test statically imports no longer withholds reach; a spy that may
  target the class's own module still does (#19507, #19818).
