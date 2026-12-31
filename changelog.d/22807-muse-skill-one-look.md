<!-- section: Changed -->
- The Muse `ripr-repair` skill now reads RIPR's list once as places to look,
  then breaks each changed behavior in a disposable copy and adds a test only
  where no existing test notices the break. It no longer ends without a test
  when no item is repair-ready (the usual case on real changes: the guided
  durable attempt is skipped and the work goes on by hand), and it no longer
  asks for a second refresh to clear the list. A repair-ready item keeps the
  guided `ripr agent repair` attempt (#22807).
