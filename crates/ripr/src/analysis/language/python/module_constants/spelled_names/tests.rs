use super::names_spelled_as_data;

fn names_class(source: &str) -> bool {
    names_spelled_as_data(source)
        .iter()
        .any(|name| name == "Stats")
}

/// Strings that only mention the class.
const MENTIONS: [&str; 9] = [
    "assert str(s) == \"Stats(total=10, read=None)\"\n",
    "assert repr(s) == \"<Stats []>\"\n",
    "assert repr(s) == f\"<Stats({str(s)!r})>\"\n",
    "f(match=\"Stats is frozen\")\n",
    "f(match=\"expected a Stats\")\n",
    "f(\"Stats-After\")\n",
    "f(\"After-Stats\")\n",
    "f(match=r\"Stats.record\\(\\) is deprecated\")\n",
    "\"\"\"Stats, built here.\"\"\"\n",
];

#[test]
fn a_mention_beside_writers_that_spell_their_targets_names_nothing() {
    for writer in [
        "",
        "from unittest.mock import patch\n",
        "monkeypatch.setattr(clock, \"now\", fake)\n",
        "monkeypatch.setattr(\n    pick(clock, 1), \"now\", fake\n)\n",
        "monkeypatch.setattr(\"time.sleep\", fake)\n",
        "monkeypatch.delattr(sys, \"flag\")\n",
        "mock.patch(\"time.sleep\")\n",
        "patch.object(clock, \"now\", new=fake)\n",
        "patch(target=\"time.sleep\", new=fake)\n",
        "patch(\"time.sleep\")\nv = Other(1, patch=5)\nassert v.patch == 5\n",
        "path = sys.modules[Other.__module__].__file__\n",
    ] {
        for mention in MENTIONS {
            assert!(
                !names_class(&format!("{writer}{mention}")),
                "{writer}{mention}"
            );
        }
    }
}

#[test]
fn a_writer_that_can_take_any_name_counts_every_word() {
    for writer in [
        "globals()[name] = fake\n",
        "globals().update(loaded)\n",
        "exec(text)\n",
        "setattr(mod, name, fake)\n",
        "setattr(mod, \"a\" + b, fake)\n",
        "setattr(mod, f\"{a}\", fake)\n",
        "setattr(*args)\n",
        "setattr(*pair, \"now\")\n",
        "patch(target, fake)\n",
        "patch(target=name)\n",
        "patch(\"app.st\" \"ats\")\n",
        "swap = mock.patch\n",
        "x, patch = 1, mock.patch\n",
        "patch(\"m.%s\" % name)\n",
        "patch.object(mod, name)\n",
        "patch.multiple(mod, **fakes)\n",
        "replace = setattr\n",
        "from unittest.mock import patch as p\n",
        "from sys import modules\n",
        "getattr(mock, \"patch\")(target)\n",
        "f(f\"{globals()}\")\n",
        "mod.__dict__[name] = fake\n",
        "sys.modules[name] = fake\n",
        "module = sys.modules[name]\n",
        "f(sys.modules)\n",
    ] {
        for mention in &MENTIONS[..8] {
            assert!(
                names_class(&format!("{writer}{mention}")),
                "{writer}{mention}"
            );
        }
    }
}

#[test]
fn a_string_that_can_be_a_written_name_names_the_class() {
    for source in [
        "f(\"Stats\")\n",
        "patch(\"app.stats.Stats\")\n",
        "patch(\"app.stats.Stats.record\")\n",
        "patch(\"app.stats.Stats.record\").start()\n",
        "p = mock.patch(\"app.stats.Stats.record\")\n",
        "with patch(\"app.stats.Stats\"):\n    pass\n",
        "@patch(\"app.stats.Stats\")\ndef test_a(s):\n    pass\n",
        "with patch(\"app.stats.Stats.__init__\"):\n    pass\n",
        "with patch(\"app.stats.Stats.record\").start():\n    pass\n",
        "mocker.patch(\"app.stats.Stats\")\n",
        "with patch(\"app.stats.Stats.record\"):\n    f(\"app.stats.Stats.record\")\n",
        "f(\"app.stats:Stats\")\n",
        "f(f\"{type(x).__module__}.Stats.record\")\n",
        "f(\"%(mod)s.Stats.record\" % names)\n",
        "f(\"Stats=Other\")\n",
        "f(\"Stats -> Other\")\n",
        "f(\"\"\"\nStats = Other\n\"\"\")\n",
        "f(\"other\\nStats\\nmore\")\n",
        "f(\"target: app.stats.Stats.record\")\n",
        "f(\"<Stats>\")\n",
        "f(Stats=1)\n",
        "f(f\"{(Stats := 1)} (Stats is\")\n",
        "x = \"Stats(\n",
    ] {
        assert!(names_class(source), "{source}");
    }
}

/// #23545: the patch replaces a member of the class, not the class.
#[test]
fn a_patched_member_leaves_the_class() {
    for source in [
        "with patch(\"app.stats.Stats.record\"):\n    pass\n",
        "with unittest.mock.patch(\"app.stats.Stats.record\", return_value=f(1)) as m:\n    pass\n",
        "with mock.patch(target=\"app.stats.Stats.record\", new=fake):\n    pass\n",
        "@mock.patch(\"app.stats.Stats.record\")\ndef test_a(m):\n    pass\n",
        "m = mocker.patch(\"app.stats.Stats.record\")\n",
        "monkeypatch.setattr(\"app.stats.Stats.record\", fake)\n",
        "monkeypatch.delattr(\"app.stats.Stats.record\")\n",
    ] {
        assert!(!names_class(source), "{source}");
        assert!(
            names_spelled_as_data(source)
                .iter()
                .any(|name| name == "record"),
            "{source}"
        );
    }
}
