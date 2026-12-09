<!-- section: Fixed -->
- A test that calls a public wrapper method through a receiver it built as the
  wrapper's own type (`let mut m: Marks = ..; m.update()`) again reaches the
  changed method the wrapper calls when another workspace function shares the
  wrapper's name; a receiver whose type is another type's, or is not
  established, stays unrelated (#18017).
