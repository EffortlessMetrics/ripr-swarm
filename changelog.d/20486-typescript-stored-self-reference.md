<!-- section: Fixed -->
- A TypeScript function that only stores itself on the object it returns
  (`return { reference: minLength, ... }`) is no longer read as recursive, so a
  changed comparison names its missing boundary input (#20486).
