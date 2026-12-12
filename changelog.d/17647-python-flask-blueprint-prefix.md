<!-- section: Fixed -->
- Python: a Flask route on a blueprint with a literal `url_prefix` (`Blueprint("auth", __name__, url_prefix="/auth")`) now matches tests that request the prefixed path (`/auth/register`). Such a change read `no_static_path` and asked for a new test even though a test already requests the route (#17647).
