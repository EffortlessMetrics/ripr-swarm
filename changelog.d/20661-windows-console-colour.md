<!-- section: Fixed -->
- On the classic Windows console, `ripr check` and `ripr doctor` no longer
  print raw colour codes such as `←[1m` around text. ripr now asks the console
  to show colours, and leaves them out when it cannot (#20661).
