#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Which imported functions cannot run a changed method (#23094).

use super::super::super::owners_tests::extract_owners;
use super::mark_quiet_imports;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const LIB: &str = "\nclass NoOption:\n    def format_message(self):\n        return 'q'\n\n\nclass FileError:\n    def format_message(self):\n        return shown(self)\n";

/// Whether `shown`, bound by `import` in `pkg/lib.py`, is quiet beside `files`.
fn quiet(import: &str, files: &[(&str, &str)]) -> Result<bool, String> {
    let lib = Path::new("pkg/lib.py");
    let source = format!("{import}\n{LIB}");
    let mut owners = extract_owners(lib, &source);
    let mut sources: HashMap<PathBuf, String> = files
        .iter()
        .map(|(file, text)| (PathBuf::from(file), text.to_string()))
        .collect();
    sources.insert(lib.to_path_buf(), source);
    mark_quiet_imports(&mut owners, std::iter::once(lib), &sources);
    owners
        .iter()
        .find(|owner| owner.name == "format_message")
        .map(|owner| owner.quiet_imports.iter().any(|name| name == "shown"))
        .ok_or_else(|| format!("no method: {import}"))
}

#[test]
fn a_function_that_cannot_run_the_method_is_quiet() -> Result<(), String> {
    let from = "from .utils import shown";
    let init = ("pkg/__init__.py", "");
    for (import, utils, more) in [
        (
            from,
            "import os\n\n\ndef shown(name):\n    return os.fspath(name)\n",
            "",
        ),
        (
            "from pkg.utils import shown",
            "def shown(name):\n    return str(name)\n",
            "",
        ),
        (
            "from .utils import show as shown",
            "def show(name):\n    return name\n",
            "",
        ),
        // An annotation runs nothing.
        (
            from,
            "import typing as t\n\nif t.TYPE_CHECKING:\n    from .lib import NoOption\n\n\ndef shown(name: 'NoOption') -> NoOption:\n    return name\n",
            "",
        ),
        // Another function of that file reaches the changed one; `shown` does not.
        (
            from,
            "from .lib import NoOption\n\n\ndef old():\n    return NoOption()\n\n\ndef shown(name):\n    return name\n",
            "",
        ),
        (
            from,
            "from .more import plain\n\n\ndef shown(name):\n    return plain(name)\n",
            "def plain(name):\n    return shown_twice(name)\n\n\ndef shown_twice(name):\n    return name * 2\n",
        ),
        // Two files that call each other.
        (
            from,
            "from .more import plain\n\n\ndef shown(name):\n    return plain(name)\n",
            "from .utils import shown\n\n\ndef plain(name):\n    return shown(name) if name else name\n",
        ),
        // Neither value changes, and `VIEWS` is not read.
        (
            from,
            "import re\n\nWORD = re.compile('q')\nKINDS = frozenset(('a', 'b'))\nVIEWS = {'q': str}\n\n\ndef shown(name):\n    return WORD.sub('q', name) if name in KINDS else name\n",
            "",
        ),
        // A library is no file of the project.
        ("from colours import shown", "", ""),
    ] {
        let files = [init, ("pkg/utils.py", utils), ("pkg/more.py", more)];
        assert!(quiet(import, &files)?, "{import}\n{utils}\n{more}");
    }
    Ok(())
}

#[test]
fn a_function_that_may_run_the_method_is_not_quiet() -> Result<(), String> {
    let from = "from .utils import shown";
    let init = ("pkg/__init__.py", "");
    for (import, utils, more) in [
        (
            from,
            "from .lib import NoOption\n\n\ndef shown(name):\n    return str(NoOption())\n",
            "",
        ),
        (
            from,
            "def shown(name):\n    from .lib import NoOption\n    return str(NoOption())\n",
            "",
        ),
        (
            from,
            "import pkg.lib\n\n\ndef shown(name):\n    return pkg.lib.NoOption()\n",
            "",
        ),
        (
            from,
            "def shown(name):\n    return name.format_message()\n",
            "",
        ),
        (
            from,
            "TABLE = {}\n\n\ndef shown(name):\n    return TABLE[name]\n",
            "",
        ),
        (
            from,
            "HOOK = None\n\n\ndef shown(name):\n    return HOOK(name)\n",
            "",
        ),
        // Another place sets `VIEWS['c']`, `NOW` or one more version of `shown`.
        (
            from,
            "VIEWS = {'q': str}\n\n\ndef shown(name):\n    return VIEWS['c'](name)\n",
            "",
        ),
        (
            from,
            "VIEWS = dict(q=str)\n\n\ndef shown(name):\n    return VIEWS['c'](name)\n",
            "",
        ),
        (
            from,
            "VIEWS = [str]\n\n\ndef add(view):\n    VIEWS.append(view)\n    return view\n\n\ndef shown(name):\n    return VIEWS[-1](name)\n",
            "",
        ),
        (
            from,
            "from contextvars import ContextVar\n\nNOW = ContextVar('now')\n\n\ndef shown(name):\n    return NOW.get().show()\n",
            "",
        ),
        (
            from,
            "from functools import singledispatch\n\n\n@singledispatch\ndef shown(name):\n    return name\n",
            "",
        ),
        (
            from,
            "import sys\n\n\ndef shown(name):\n    return sys.modules[name]\n",
            "",
        ),
        (
            from,
            "from .more import *\n\n\ndef shown(name):\n    return plain(name)\n",
            "",
        ),
        // What it calls reaches the class, one file further.
        (
            from,
            "from .more import plain\n\n\ndef shown(name):\n    return plain(name)\n",
            "from . import lib\n\n\ndef plain(name):\n    return lib.NoOption()\n",
        ),
        // Not a function, not there, or in a file that does not parse.
        (from, "class shown:\n    pass\n", ""),
        (from, "shown = str\n", ""),
        (from, "", ""),
        (from, "def shown(name:\n", ""),
        ("from . import utils as shown", "", ""),
        ("from importlib import import_module as shown", "", ""),
        ("import pkg.utils as shown", "", ""),
        ("from .gone import shown", "", ""),
    ] {
        let files = [init, ("pkg/utils.py", utils), ("pkg/more.py", more)];
        assert!(!quiet(import, &files)?, "{import}\n{utils}\n{more}");
    }
    // Two files that the import may mean.
    let one = "def shown(name):\n    return name\n";
    let both = [("a/kit.py", one), ("b/kit.py", one)];
    assert!(!quiet("from kit import shown", &both)?);
    Ok(())
}
