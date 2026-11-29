<!-- section: Fixed -->
- A `-diff` or `binary` Git attribute, or a diff driver marked `binary`, no
  longer hides a changed source file from `ripr check` or turns its hunks
  into a binary payload in the `pr.diff` a CI packet records. The attribute
  can live in `.git/info/attributes` or a personal attributes file, so one
  checkout analyzed the file and another reported it unread. ripr now reads
  such a file again as text. The same holds for an attribute committed in
  `.gitattributes`: a text source file marked `-diff` or `binary` there was
  reported as unread and is now analyzed. A source file whose changed lines
  hold a NUL byte (a UTF-16 file, for example) is still reported as unread,
  and that message now names this cause (#14230).
