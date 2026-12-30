<!-- section: Fixed -->
- A changed TypeScript or JavaScript line that starts with a block comment
  (`/* limit */ if (v > 11) return 1;`) gets the same finding as the line
  without the comment. Before, `ripr check` left it out of the report (#22886).
