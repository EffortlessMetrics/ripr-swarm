# Fixture: python_ternary_local_target_foreign_field

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

A Django-style view method `StatusView.get` assigns `status_code = 200 if self.healthy else 500` to a local and returns it under the `"status"` key. The only related test calls `.get("/")` on an unrelated `FakeClient` and asserts `response.status_code == 200`. The shape comes from django-health-check (real-repo sweep, #17644).

## When

The unhealthy branch changes from `500` to `503`. The test passes before and after the edit.

## Then

One `weakly_exposed` finding. The assigned name `status_code` is a local of the method, so the same word on another object's field is not the changed sink.

## Must Not

Credit `changed_sink_token` on `response.status_code` and report the edit as `exposed`. Before #17644 it did, while every test passes.
