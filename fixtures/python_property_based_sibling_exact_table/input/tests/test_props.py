from hypothesis import given
from hypothesis import strategies as st

from names import canonicalize


@given(name=st.text())
def test_canonicalize_idempotent(name):
    once = canonicalize(name)
    assert canonicalize(once) == once
