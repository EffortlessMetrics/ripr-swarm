<!-- section: Fixed -->
- `ripr gate`: a change in a language ripr does not read (Go, Java and so on) no longer reads `pass`. The decision is `advisory` with a warning that names the language (#21218). When the gate exits 0 although a changed file was not judged, one console line now says so (#21220).
- `ripr gate`: a run that stops on a wrong option, or because it could not clear its output, no longer leaves the decision of an earlier run in `gate-decision.json` and `.md` (#21223).
