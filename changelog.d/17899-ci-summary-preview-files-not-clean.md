<!-- section: Fixed -->
- The generated workflow's job summary no longer opens with "No
  changed-behavior spot with weak test evidence" on a pull request whose
  changed Python, TypeScript or JavaScript files have findings. The review
  report behind that line lists Rust seams only; the summary now says those
  files are not covered by it, counts their findings from the diff check
  report and names the first one. The summary-comment step's log no longer
  says "No findings" for such a pull request (#17899).
