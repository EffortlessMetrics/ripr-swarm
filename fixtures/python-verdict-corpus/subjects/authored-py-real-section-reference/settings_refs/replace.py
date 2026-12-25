"""References between the sections of a settings file."""

from settings_refs.reference import ReferenceReplacer
from settings_refs.section import Section
from settings_refs.text import as_command, as_text


class SectionReferences(ReferenceReplacer):
    """Looks a reference up in the sections it was made with."""

    def __init__(self, sections, *, command=False):
        self.sections = sections
        self.command = command

    def lookup(self, section, key, chain):
        return self._load_from_sections(section, key, chain)

    def _load_from_sections(self, name, key, chain):
        for section in self.sections:
            if section.name == name:
                if key == "env":
                    return "\n".join(section.env_lines())
                return as_text(section.load(key))
        raise KeyError(f"no section {name}")
