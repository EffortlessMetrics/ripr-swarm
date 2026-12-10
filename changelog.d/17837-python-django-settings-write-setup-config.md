<!-- section: Fixed -->
- Python: a Django verify command no longer reads `high` in three cases
  where it may not run. Reading `DJANGO_SETTINGS_MODULE` (or naming it in
  a message) no longer counts as configuring settings; only an environment
  write or `settings.configure(...)` does. For `python -m pytest`, only the
  one configuration file pytest selects counts, so a settings entry in a
  file pytest ignores no longer counts. For plain `python -m unittest`, the
  test module or a package `__init__.py` must also call `django.setup()`,
  because naming the settings alone does not load the installed apps. These
  routes now read `low` with `suggested_verify_django_settings: unconfigured`
  (#17837).
