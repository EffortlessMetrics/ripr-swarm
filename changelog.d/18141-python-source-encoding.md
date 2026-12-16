<!-- section: Fixed -->
- When a changed Python file or an unchanged test declares Latin-1 and contains non-ASCII bytes, `ripr check` names the encoding and explains how to convert the file to UTF-8. The limitation also names other declared encodings when UTF-8 decoding fails (#18141).
