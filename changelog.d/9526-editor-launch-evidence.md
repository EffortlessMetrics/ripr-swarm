<!-- section: Internal / CI -->
- Editor journey logs record launcher exit and suite progress. The Windows hang hunt
  copies a journey's console output only after every process that inherited it has closed
  it, records `output_complete` per iteration (a held file fails the iteration as
  `output_writer_held` instead of passing with a partial copy), proves that check with a
  held-writer control, and targets cleanup at the stalled launcher's process tree (#9526).
