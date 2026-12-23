<!-- section: Fixed -->
- Python: `assertIn(str(exc), (msg1, msg2))` and equivalent literal-container membership after a bound exception now credit a changed raise message when the old text is one literal member and the new text is not. A container with other members counts only when the test calls the changed function directly and no other `raise` in its module can give one of them (#17436).
