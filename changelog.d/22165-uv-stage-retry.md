<!-- section: Internal / CI -->
- The `pypi_consumer` packaging test now retries a transient dropped `uv` bootstrap download a bounded number of times (keeping the last error) instead of failing once on a mid-file connection reset, while real install failures still fail immediately (#22165).
