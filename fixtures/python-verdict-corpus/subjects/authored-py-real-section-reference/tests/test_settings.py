import pytest

from settings_refs.settings import Settings


@pytest.fixture
def settings():
    def make(**sections):
        return Settings(sections)

    return make


def test_plain_value(settings):
    assert settings(base={"title": "docs"}).get("base", "title") == "docs"


def test_reference_to_text(settings):
    loaded = settings(base={"title": "docs"}, site={"title": "{[base]title} site"})
    assert loaded.get("site", "title") == "docs site"


def test_reference_to_env_lines(settings):
    loaded = settings(base={"env": "A=1\n\n B=2"}, site={"env": "{[base]env}"})
    assert loaded.get("site", "env") == "A=1\nB=2"


@pytest.mark.parametrize("command", ["build --all", 'build "two words"'])
def test_reference_to_a_command(settings, command):
    loaded = settings(base={"command": command}, site={"command": "{[base]command}"})
    assert loaded.get("site", "command") == command


def test_unknown_section(settings):
    with pytest.raises(KeyError):
        settings(site={"title": "{[base]title}"}).get("site", "title")
