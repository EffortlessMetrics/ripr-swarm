<!-- section: Fixed -->
- A changed assignment in a one-line TypeScript or JavaScript function body
  (`const add = (x) => { sum = sum + x; }`) is no longer taken for the default
  of a destructured field, so tested code keeps its credit. (#22980)
