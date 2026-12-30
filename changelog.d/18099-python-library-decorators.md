<!-- section: Fixed -->
- Python: a Celery task (`@app.task`, `@shared_task`) or signal receiver
  (`@receiver(...)`, `@task_prerun.connect`) whose result a test checks through
  a direct call is read as if it had no decorator, instead of `static_unknown`
  with `decorator_indirection`. Options that change the call, such as
  `bind=True` or `base=`, keep the limit (#18099).
