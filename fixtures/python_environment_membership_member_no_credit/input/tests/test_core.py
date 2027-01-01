import os
from unittest import mock

import pytest

from pkg.core import disabled


@pytest.mark.parametrize("flag", ["1", "true"])
def test_disabled_patch_dict(flag):
    with mock.patch.dict(os.environ, {"PKG_DISABLED": flag}, clear=True):
        assert disabled() is True


@pytest.mark.parametrize("flag", ["1", "true"])
def test_disabled_setenv(flag, monkeypatch):
    monkeypatch.setenv("PKG_DISABLED", flag)
    assert disabled() is True
