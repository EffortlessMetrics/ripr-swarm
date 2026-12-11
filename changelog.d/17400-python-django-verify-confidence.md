<!-- section: Fixed -->
- Python: the suggested verify command for a test module that imports Django
  is no longer `high` confidence when ripr cannot see Django settings
  configured for it. It now reads `low`, with an added evidence line
  `suggested_verify_django_settings: unconfigured`, because the printed
  command would stop with `ImproperlyConfigured` before any test runs.
  Settings count as configured when the test module sets
  `DJANGO_SETTINGS_MODULE` or calls `settings.configure`. For a `unittest`
  command, a package `__init__.py` above the test module that does so also
  counts; for a pytest command, `DJANGO_SETTINGS_MODULE` or `--ds` in the
  pytest config, or a `conftest.py` that does so, counts instead (#17400).
