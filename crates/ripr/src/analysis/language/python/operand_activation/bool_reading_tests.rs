#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Pins for where a `bool` in the module can only be the builtin (#21863).

use super::bool_is_builtin;

#[test]
fn a_bool_that_is_only_read_or_annotates_is_the_builtin() {
    for source in [
        "def f(x) -> bool:\n    return bool(x)\n",
        "def f(\n    x: bool = False,\n    *,\n    y: list[bool],\n) -> None:\n    pass\n",
        "async def f(x: int) -> dict[str, bool]:\n    return not bool(x)\n",
        "def f(x: \"bool | None\" = None) -> \"bool\":\n    return x\n",
        "class Keeper:\n    flag: bool\n    kind: type = bool\n    self.other: bool = bool(1)\n",
        "def f(x):\n    \"\"\"Say so.\n\n    Returns:\n        bool: True if x == 1.\n    \"\"\"\n",
        "from typing import Any  # bool: see below\n",
        "def f(x, kind=bool):\n    return isinstance(x, (bool, int))\n",
        "KINDS = (bool, int)\nNAMES: dict = {bool: \"b\"}\n",
        "x = 1; y: bool = True\n",
        "msg = f\"cannot convert to bool: {x!r}\"\n",
        // #22118: `for` / `lambda` in the same module must not cancel a read of `bool`.
        "def flags(values):\n    return [v for v in values if isinstance(v, bool)]\n",
        "def any_bool(values):\n    return any(isinstance(v, bool) for v in values)\n",
        "def predicate():\n    return lambda v: isinstance(v, bool)\n",
        "def kinds():\n    for kind in (bool, int):\n        pass\n",
        "def f():\n    return bool\n",
        "def f(kind):\n    return kind is bool\n",
        "def f(v):\n    return type(v) == bool\n",
        "def f(v):\n    return v in (bool,)\n",
        "def f():\n    match x:\n        case bool():\n            pass\n",
        "def f():\n    return {\"type\": bool}\n",
        "def f(xs):\n    return filter(lambda v: isinstance(v, bool), xs)\n",
        "def f(xs):\n    return {\"k\": lambda v: isinstance(v, bool)}\n",
    ] {
        assert!(bool_is_builtin(source), "{source}");
    }
}

#[test]
fn a_bool_that_may_be_rebound_is_not() {
    for source in [
        "bool = str\n",
        "bool: type = str\n",
        "flag = bool = str\n",
        "flag, bool = 1, str\n",
        "(\n    flag,\n    bool,\n) = 1, str\n",
        "def f(bool):\n    pass\n",
        "def f(x, bool: type = str):\n    pass\n",
        "def f(x=lambda bool: 1):\n    pass\n",
        "def f(x: (bool := str)) -> bool:\n    return x\n",
        "def f() -> bool: bool = 1\n",
        "def bool(x) -> bool:\n    return x\n",
        "class bool:\n    pass\n",
        "for (flag, bool) in pairs():\n    pass\n",
        "with opened((1, 2)) as (flag, bool):\n    pass\n",
        "if size: from copy import copy as bool\n",
        "from tools import *\n",
        "try: from tools import *\nexcept ImportError: pass\n",
        "from tools import bool\n",
        "match size:\n    case [bool]:\n        pass\n",
        "match size:\n    case Flag(bool):\n        pass\n",
        "globals()[\"bool\"] = str\n",
        "globals().update(bool=str)\n",
        "setattr(builtins, \"bool\", str)\n",
        "builtins.bool = str\n",
        "msg = f\"{(bool := 1)}\"\n",
        "f\"{(bool := str)}\"\n",
        "marker: f\"{(bool := str)}\"\n",
        "exec(\"bool = str\")\n",
        "def f(:\n",
        // #22118: comprehension targets, lambda parameters and case captures still bind.
        "[x for bool in xs]\n",
        "lambda bool: 1\n",
        "match x:\n    case Flag(bool):\n        pass\n",
        "import a, bool\n",
        "from m import a, bool\n",
        "from m import (a, bool)\n",
        "global a, bool\n",
        "nonlocal a, bool\n",
        "del bool\n",
        "del a, bool\n",
        "bool += 1\n",
        "except Exception as bool:\n    pass\n",
    ] {
        assert!(!bool_is_builtin(source), "{source}");
    }
}
