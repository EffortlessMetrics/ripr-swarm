<!-- section: Fixed -->
- `ripr doctor` names a missing pytest plainly ("pytest is not installed for
  PATH `python`, so the printed verify command (`python -m pytest ...`)
  cannot run") instead of quoting "Traceback (most recent call last):". Any
  runtime probe that dies with a Python traceback now quotes the exception
  line, not the traceback header (#17440).
