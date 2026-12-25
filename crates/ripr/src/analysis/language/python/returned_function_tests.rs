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
    mark_returned_functions(&mut owners, file, &sources, &|_, _| may_rebind);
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
        format!(
            "{}\n\n@mark\ndef price(x):\n    return x * 2\n",
            MARKS
        ),
        "from pkg.marks import mark\n\n\nclass Shop:\n    @mark\n    def price(self, x):\n        return x * 2\n".to_string(),
    ] {
        assert!(handed_back(MARKS, &calc, false), "{calc}");
    }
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
