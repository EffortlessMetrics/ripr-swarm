<!-- section: Fixed -->
- `ripr status` repeats the last `ripr pilot` summary only when a run in this
  checkout wrote it. It leaves out a summary that Git tracks and says so. A
  repair attempt is read only when its recorded root and follow-up command are
  the ones `ripr` writes (#17514).
