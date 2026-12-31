<!-- section: Fixed -->
- Python: an edit inside a plain multi-line string that stands as a statement of its own no longer gives a finding, wherever the string stands. The text was read as code unless the string was a docstring or followed a module or class assignment (#21335). An f-string, a bytes literal, and an edit that puts code into such quotes or takes it out keep their finding.
