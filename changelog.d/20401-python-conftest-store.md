<!-- section: Fixed -->
- Python: a `conftest.py` that replaces a function of `sqlite3`, `socket`,
  `smtplib`, `ftplib` or `webbrowser`, such as
  `sqlite3.connect = logging_connect`, no longer turns every finding below it
  into `static_unknown` when neither the changed code, the test nor another
  conftest can use the replaced module. When the limit stays, it names the
  conftest line (#20401).
