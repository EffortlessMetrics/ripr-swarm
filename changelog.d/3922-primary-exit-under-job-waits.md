<!-- section: Fixed -->
- On Windows, ripr's bounded subprocess calls again finish when the command itself exits. A dependency update (process-wrap 10.0.2) had made them wait for every process the command started, so a command that left a background helper running held ripr until its time limit. The helper is still ended when ripr releases the command (#3922).
