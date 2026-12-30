<!-- section: Fixed -->
- A changed Python `raise` whose message is held in a local (`msg = "..."`,
  then `raise TypeError(msg)`) starts the guided repair too, when the line
  before the raise sets the local (#22006).
