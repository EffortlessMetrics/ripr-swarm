<!-- section: Fixed -->
- `ripr check` no longer crashes with a rare segmentation fault on Linux after
  its analysis has finished. It let go of a worker thread at the moment that
  thread was exiting, which glibc can answer by reading freed memory (#17818).
