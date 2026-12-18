<!-- section: Fixed -->
- A Rust `type Sender<T> = Receiver<T>;` alias inside one test's body no longer
  withholds the receiver relation from a `Sender` annotation in another test of
  the same file: a block-scoped alias cannot reach a sibling test. An alias at
  module level or in the test's own body still withholds it (#19509).
