#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Tests for decorators that hand the function back (#21266).

use super::owners_tests::extract_owners;
use super::returned_function::mark_returned_functions;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const MARKS: &str = "KIND = 1\nALL = []\nTABLE: dict = {}\n\n\ndef mark(f):\n    \"\"\"Doc.\"\"\"\n    f.kind = KIND\n    return f\n";
const CALC: &str = "from pkg.marks import mark\n\n\n@mark\ndef price(x):\n    return x * 2\n";

/// Whether `price` in `calc` reads as handed back by its decorator, when the
/// module of the decorator is `marks`.
fn handed_back(marks: &str, calc: &str, may_rebind: bool) -> bool {
    let file = Path::new("src/pkg/calc.py");
    let sources: HashMap<PathBuf, String> = [
        (file.to_path_buf(), calc.to_string()),
        (PathBuf::from("src/pkg/marks.py"), marks.to_string()),
    ]
    .into();
    let mut owners = extract_owners(file, calc);
    mark_returned_functions(
        &mut owners,
        file,
        &sources,
        &|_, _| may_rebind,
        &Default::default(),
    );
    owners
        .iter()
        .any(|owner| owner.name == "price" && !owner.returned_by_decorators.is_empty())
}

#[test]
fn a_decorator_that_returns_the_function_is_read() {
    let marked = |line: &str| MARKS.replace("f.kind = KIND", line);
    for marks in [
        MARKS.to_string(),
        marked("ALL.append(f)"),
        marked("TABLE[f.__name__] = f"),
        marked("pass").replace("    pass\n", ""),
        "import functools\n\n\ndef mark(f):\n    @functools.wraps(f)\n    def inner(*args, **kwargs):\n        print(1)\n        return f(*args, **kwargs)\n    return inner\n".to_string(),
    ] {
        assert!(handed_back(&marks, CALC, false), "{marks}");
    }
    for calc in [
        CALC.replace("pkg.marks", ".marks"),
        CALC.replace("import mark", "import mark as m").replace("@mark", "@m"),
        "from pkg.marks import mark\n\n\nclass Shop:\n    @mark\n    def price(self, x):\n        return x * 2\n".to_string(),
    ] {
        assert!(handed_back(MARKS, &calc, false), "{calc}");
    }
    let own = format!("{MARKS}\n\n@mark\ndef price(x):\n    return x * 2\n");
    assert!(handed_back("", &own, false), "{own}");
}

#[test]
fn a_decorator_that_may_replace_the_function_keeps_the_limit() {
    let marked = |line: &str| MARKS.replace("f.kind = KIND", line);
    for marks in [
        MARKS.replace("return f", "return other"),
        MARKS.replace("    return f\n", ""),
        MARKS.replace("def mark(f)", "def mark(f, g=None)"),
        MARKS.replace("def mark(f)", "@wrap\ndef mark(f)"),
        MARKS.replace("def mark(f)", "async def mark(f)"),
        marked("f = other"),
        marked("f.__code__ = other.__code__"),
        marked("f.kind = change(f)"),
        marked("change(f)"),
        marked("OTHER.append(f)"),
        marked("OTHER[f.__name__] = f"),
        marked("TABLE[change(f)] = f"),
        marked("if f.kind: return other"),
        format!("{MARKS}\n\nmark = other\n"),
        format!("{MARKS}\n\ndef mark(f):\n    return other\n"),
        marked("ALL.append(f)").replace("ALL = []", "ALL = Registry()"),
        marked("ALL.append(f)").replace("ALL = []", "ALL = []\nALL = Registry()"),
        "def mark(f):\n    def inner(*args):\n        return 4\n    return inner\n".to_string(),
    ] {
        assert!(!handed_back(&marks, CALC, false), "{marks}");
    }
    for calc in [
        CALC.replace("pkg.marks", "library"),
        CALC.replace("@mark", "@mark(1)"),
        CALC.replace("\n\n\n@mark", "\nmark = other\n\n\n@mark"),
        CALC.replace("import mark\n", "import mark\nfrom pkg.more import *\n"),
        format!("{CALC}\n\ndef price(x):\n    return 4\n"),
        "from pkg.marks import mark\n\n\nclass Shop:\n    def mark(f):\n        return other\n\n    @mark\n    def price(self, x):\n        return x * 2\n".to_string(),
        "from pkg.marks import mark\n\n\ndef build(mark):\n    @mark\n    def price(x):\n        return x * 2\n    return price\n".to_string(),
    ] {
        assert!(!handed_back(MARKS, &calc, false), "{calc}");
    }
    // The decorated function's own name is bound again, so another function
    // may answer the calls.
    for rebinding in [
        "try:\n    from _fast import price\nexcept ImportError:\n    pass\n",
        "from pkg.other import price\n",
        "from pkg.other import *\n",
        "price = trace(price)\n",
        "if FAST:\n    price = trace(price)\n",
        "if FAST:\n    def price(x):\n        return 4\n",
        "for price in HANDLERS:\n    pass\n",
        "def boot():\n    global price\n    price = trace(price)\n",
    ] {
        let calc = format!("{CALC}\n\n{rebinding}");
        assert!(!handed_back(MARKS, &calc, false), "{calc}");
    }
    const SHOP: &str = "from pkg.marks import mark\n\n\nclass Shop:\n    @mark\n    def price(self, x):\n        return x * 2\n";
    for rebinding in [
        "\n    price = trace(price)\n",
        "\n    if FAST:\n        from pkg.other import price\n",
        "\n\nShop.price = trace(Shop.price)\n",
        "\n\nShop = trace(Shop)\n",
    ] {
        let calc = format!("{SHOP}{rebinding}");
        assert!(!handed_back(MARKS, &calc, false), "{calc}");
    }
    let local = format!("{CALC}\n\ndef total(xs):\n    price = 1\n    return price\n");
    assert!(
        handed_back(MARKS, &local, false),
        "a local of another function"
    );
    assert!(
        !handed_back(MARKS, CALC, true),
        "a file rebinds the decorator"
    );
}

#[test]
fn a_mark_that_other_code_acts_on_keeps_the_limit() {
    let file = Path::new("src/pkg/calc.py");
    let decorators = |marks: &str, other: &str| -> Vec<bool> {
        let sources: HashMap<PathBuf, String> = [
            (file.to_path_buf(), CALC.to_string()),
            (PathBuf::from("src/pkg/marks.py"), marks.to_string()),
            (PathBuf::from("src/pkg/base.py"), other.to_string()),
        ]
        .into();
        let mut owners = extract_owners(file, CALC);
        mark_returned_functions(
            &mut owners,
            file,
            &sources,
            &|_, _| false,
            &Default::default(),
        );
        owners
            .iter()
            .flat_map(|owner| &owner.returned_by_decorators)
            .map(|returning| returning.stores)
            .collect()
    };
    let wraps = "for name, fn in vars(cls).items():\n    if getattr(fn, \"kind\", 0):\n        setattr(cls, name, wrap(fn))\n";
    assert_eq!(decorators(MARKS, "OTHER = 1\n"), [false]);
    assert!(decorators(MARKS, wraps).is_empty(), "a file reads the mark");
    let beside = format!(
        "{MARKS}\n\ndef close(cls):\n    {}",
        wraps.replace('\n', "\n    ")
    );
    assert!(decorators(&beside, "").is_empty(), "its own file does");
    // A metaclass puts the wrapped function into the class namespace.
    let meta = format!(
        "{MARKS}\n\nclass Meta(type):\n    def __new__(cls, name, bases, space):\n        for key, fn in list(space.items()):\n            if getattr(fn, \"kind\", 0):\n                space[key] = wrap(fn)\n        return super().__new__(cls, name, bases, space)\n"
    );
    assert!(decorators(&meta, "").is_empty(), "a metaclass beside it");
    let reads = format!("{MARKS}\n\ndef kind_of(f):\n    return getattr(f, \"kind\", 0)\n");
    assert_eq!(decorators(&reads, ""), [false], "a plain read");
    for store in ["ALL.append(f)", "TABLE[f.__name__] = f"] {
        let marks = MARKS.replace("f.kind = KIND", store);
        assert_eq!(decorators(&marks, wraps), [true], "{store}");
    }
}

const COMPAT: &str = "import sys\n\nif sys.version_info >= (3, 12):\n    from typing import override\nelse:\n    from typing_extensions import override\n";
const MARKED: &str = "from pkg.marks import override\n\n\nclass Shop:\n    @override\n    def price(self, x):\n        return x * 2\n";

#[test]
fn given_a_typing_marker_handed_on_by_a_workspace_module_then_the_method_is_handed_back() {
    for compat in [
        COMPAT.to_string(),
        "try:\n    from typing import override\nexcept ImportError:\n    from typing_extensions import override\n".to_string(),
        "try:\n    from typing import override\nexcept ImportError:\n    def override(method):\n        \"\"\"Doc.\"\"\"\n        return method\n".to_string(),
        "from typing_extensions import override\n".to_string(),
        // The fallback sets what the typing modules' own marker sets.
        "try:\n    from typing import override\nexcept ImportError:\n    def override(method, /):\n        try:\n            method.__override__ = True\n        except (AttributeError, TypeError):\n            pass\n        return method\n".to_string(),
        "try:\n    from typing import override\nexcept ImportError:\n    def override(method):\n        method.__override__ = True\n        return method\n".to_string(),
        "try:\n    from typing import override\nfinally:\n    from typing import final as override\n".to_string(),
        // Prose that names a guarded word is no code.
        format!("\"\"\"Shims for optional modules.\"\"\"\n{COMPAT}"),
        // Another function of the module does not count for the name.
        format!("{COMPAT}\ndef same(method):\n    return method\n"),
        "from typing import final as override\n".to_string(),
        COMPAT.replace("else:", "elif sys.version_info >= (3, 8):"),
    ] {
        assert!(handed_back(&compat, MARKED, false), "{compat}");
    }
    assert!(handed_back(
        COMPAT,
        &MARKED.replace("pkg.marks", ".marks"),
        false
    ));
}

#[test]
fn given_a_marker_module_that_may_bind_another_function_then_the_limit_stays() {
    let fallback = "try:\n    from typing import override\nexcept ImportError:\n    def override(method):\n        return method\n";
    for compat in [
        // Another module's function of the name.
        COMPAT.replace("typing_extensions", "pkg.wrappers"),
        COMPAT.replace("from typing_extensions", "from .typing_extensions"),
        COMPAT.replace(
            "typing_extensions import override",
            "typing_extensions import deprecated as override",
        ),
        "from typing import overload as override\n".to_string(),
        "from typing import cast as override\n".to_string(),
        // A fallback that is not the identity.
        fallback.replace("return method", "return wrap(method)"),
        fallback.replace("def override(method)", "def override(method, other=None)"),
        fallback.replace("    def override", "    @wrap\n    def override"),
        fallback.replace(
            "        return method",
            "        method.done = True\n        return method",
        ),
        fallback.replace("return method", "return wrap"),
        fallback.replace("def override(method)", "def override(method=None)"),
        fallback.replace("def override(method)", "def override(method, *rest)"),
        fallback.replace("def override(method)", "def override(method, **rest)"),
        fallback.replace("def override(method)", "def override(method, *, other)"),
        fallback.replace("        return method", "        method.__override__ = wrap\n        return method"),
        fallback.replace("        return method", "        other.__override__ = True\n        return method"),
        fallback.replace("        return method", "        try:\n            method.__override__ = True\n        except TypeError:\n            return wrap\n        return method"),
        fallback.replace("        return method", "        try:\n            method.__override__ = True\n        except (yield method):\n            pass\n        return method"),
        fallback.replace("        return method", "        try:\n            method.__override__ = True\n        except pick(method):\n            pass\n        return method"),
        // The marker is replaced in the typing module before the import.
        "import typing\ntyping.final = wrap\nfrom typing import final as override\n".to_string(),
        "import typing\ntyping.override = wrap\nfrom typing import override\n".to_string(),
        "try:\n    from typing import override\nfinally:\n    override = wrap\n".to_string(),
        // An identity function of another name beside a rebinding.
        format!("{COMPAT}\ndef same(method):\n    return method\n\noverride = wrap\n"),
        // Writes behind the walk.
        format!("{COMPAT}\nimport sys\nsys.override = wrap\n"),
        "from typing import TYPE_CHECKING\n\nif TYPE_CHECKING:\n    from typing import override\nelse:\n    def __getattr__(name):\n        return wrap\n".to_string(),
        format!("{COMPAT}\nframe().f_globals['override'] = wrap\n"),
        format!("{COMPAT}\nframe().f_locals['override'] = wrap\n"),
        format!("{COMPAT}\nnamespace(inspect.currentframe())['override'] = wrap\n"),
        format!("{COMPAT}\nnamespace(sys._getframe())['override'] = wrap\n"),
        fallback.replace("        return method", "        try:\n            method.__override__ = True\n        except TypeError as method:\n            pass\n        return method"),
        fallback.replace("        return method", "        try:\n            method.__override__ = True\n        except TypeError:\n            pass\n        else:\n            method = wrap\n        return method"),
        fallback.replace("        return method", "        try:\n            method.__override__ = True\n        except TypeError:\n            pass\n        finally:\n            method = wrap\n        return method"),
        format!("{COMPAT}\nfrom sys import modules\nmodules[__name__] = Other()\n"),
        format!("{COMPAT}\nfrom sys import modules as table\ntable[__name__] = other\n"),
        format!("{COMPAT}\nimport sys as system\nsystem.modules[__name__] = other\n"),
        format!("{COMPAT}\nimport sys as system\ngetattr(system, 'modules')[__name__] = other\n"),
        // A binding beside the accepted ones.
        format!("{COMPAT}\noverride = wrap\n"),
        format!("{COMPAT}\ndef install():\n    global override\n    override = wrap\n"),
        format!("{COMPAT}\nfor override in []:\n    pass\n"),
        format!(
            "{COMPAT}\nwith open('x') as handle:\n    from typing import override\n    override = handle\n"
        ),
        format!("{COMPAT}\nif (override := wrap):\n    pass\n"),
        format!("{COMPAT}\nfrom pkg.wrappers import *\n"),
        format!("{COMPAT}\nglobals()['override'] = wrap\n"),
        format!("{COMPAT}\ndel override\n"),
        format!("{COMPAT}\nclass Other:\n    def override(self):\n        return 1\n"),
        // No typing import at all, and a function that does not hand back.
        "def override(method):\n    return wrap(method)\n".to_string(),
    ] {
        assert!(!handed_back(&compat, MARKED, false), "{compat}");
    }
    // Another file may rebind the name in the marker module.
    assert!(!handed_back(COMPAT, MARKED, true));
    // The call form runs the marker on something else.
    assert!(!handed_back(
        COMPAT,
        &MARKED.replace("@override", "@override(1)"),
        false
    ));
    // The owner's file binds the name a second time.
    assert!(!handed_back(
        COMPAT,
        &format!("{MARKED}\noverride = wrap\n"),
        false
    ));
}

#[test]
fn given_a_workspace_module_named_typing_then_the_marker_is_not_trusted() {
    let file = Path::new("pkg/calc.py");
    let calc = MARKED;
    for (shadow, expected) in [("typing_extensions.py", false), ("pkg/other.py", true)] {
        let sources: HashMap<PathBuf, String> = [
            (file.to_path_buf(), calc.to_string()),
            (PathBuf::from("pkg/marks.py"), COMPAT.to_string()),
            (
                PathBuf::from(shadow),
                "def override(f):\n    return wrap(f)\n".to_string(),
            ),
        ]
        .into();
        let mut owners = extract_owners(file, calc);
        mark_returned_functions(
            &mut owners,
            file,
            &sources,
            &|_, _| false,
            &Default::default(),
        );
        assert_eq!(
            owners
                .iter()
                .any(|owner| owner.name == "price" && !owner.returned_by_decorators.is_empty()),
            expected,
            "{shadow}"
        );
    }
}
