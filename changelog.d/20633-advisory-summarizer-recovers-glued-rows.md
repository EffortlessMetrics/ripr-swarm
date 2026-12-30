<!-- section: Internal / CI -->
- The Windows advisory summarizer now recovers a libtest result row that
  follows other text on its line — a sibling child spawned with inherited
  stdio (cargo `Compiling ...`, a git CRLF warning, a PowerShell CLIXML
  document) can end its partial output exactly where the next row starts —
  instead of losing the row and refusing the sample as incomplete evidence
  (#20633). The recovered boundary must carry a test identity, and the same
  ownership guards that apply to anchored rows apply to recovered ones, so
  prose that merely ends with the outcome shape is not credited to an
  invented subject.
