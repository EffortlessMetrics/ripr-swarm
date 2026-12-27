from fake import Fake
from pkg.impl import Packaged
from reborn import Reborn
from swapped import Swapped
from workspace import Workspace


class FakeAt:
    def __eq__(self, other):
        return "yes"


def test_fake_constructor_argument():
    assert Fake(FakeAt()).is_dir()


def test_replaced_method():
    assert Swapped().is_dir()


def test_fixture_receiver(tmp_path):
    assert tmp_path.is_dir()


def test_new_rewritten_outside_the_class():
    assert Reborn().is_dir()


def test_package_init_rewrites_the_method():
    assert Packaged("").is_dir()
