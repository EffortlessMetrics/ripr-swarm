"""Reads one value and replaces the references in it."""

from settings_refs.replace import SectionReferences
from settings_refs.section import Section


class Settings:
    def __init__(self, sections):
        self._sections = [Section(name, values) for name, values in sections.items()]

    def get(self, name, key):
        replacer = SectionReferences(self._sections, command=key == "command")
        for section in self._sections:
            if section.name == name:
                return replacer(section.raw(key), [f"{name}.{key}"])
        raise KeyError(f"no section {name}")
