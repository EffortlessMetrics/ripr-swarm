from rules import Fake, Swapped, Workspace


class FakeAt:
    def endswith(self, suffix):
        return "yes"


def test_fake_constructor_argument():
    assert Fake(FakeAt()).is_dir()


def test_replaced_method():
    assert Swapped().is_dir()


def test_fixture_receiver(tmp_path):
    assert tmp_path.is_dir()
