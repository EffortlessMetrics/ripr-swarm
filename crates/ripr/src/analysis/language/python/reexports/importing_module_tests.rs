#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! A module that only imports a class or function identifies it (#21329).

use crate::analysis::language::python::reexport_tests::{analyze_one_line, related_names};
use crate::domain::{ExposureClass, Finding};

const TIME: &str = "def delta(days):\n    years = round(days / 365)\n    return str(years)\n";
const TEST: &str =
    "from app import http\n\n\ndef test_delta():\n    assert http.delta(730) == \"2\"\n";
const WRITER: &str = "class Writer:\n    def __init__(self, out):\n        self.out = out\n\n    def _put(self, chunk):\n        self.out.append(chunk + 2)\n\n    def write(self, chunk):\n        self._put(chunk)\n";

/// The finding of the changed line 2 of `delta`, with `http` as `app/http.py`.
fn delta_finding(http: &str, test: &str) -> Result<Finding, String> {
    analyze_one_line(
        "importing-module",
        &[
            ("app/__init__.py", ""),
            ("app/time.py", TIME),
            ("app/other.py", TIME),
            ("app/http.py", http),
            ("tests/test_http.py", test),
        ],
        "app/time.py",
        2,
    )
}

#[test]
fn a_module_that_imports_the_name_identifies_it() -> Result<(), String> {
    for http in [
        "from .time import delta\n",
        "from app.time import delta\n\n__all__ = (\"delta\",)\n",
        "from .time import delta\n\n\ndef caller():\n    return delta(1)\n",
    ] {
        for test in [
            TEST.to_string(),
            TEST.replace("from app import http", "import app.http")
                .replace("assert http.", "assert app.http."),
            TEST.replace("from app import http", "from app.http import delta")
                .replace("assert http.", "assert "),
        ] {
            let finding = delta_finding(http, &test)?;
            assert_eq!(finding.class, ExposureClass::Exposed, "{http}{test}");
            assert_eq!(related_names(&finding), ["test_delta"]);
        }
    }
    Ok(())
}

#[test]
fn a_module_that_may_bind_the_name_to_something_else_does_not() -> Result<(), String> {
    for http in [
        "from .time import *\n",
        "from .other import delta\n",
        "from .time import delta as later\n\n\ndef delta(days):\n    return \"2\"\n",
        "from .time import delta\n\ndelta = str\n",
        "from .time import delta\nfrom .other import delta\n",
        "from .time import delta\n\nif FAST:\n    from .other import delta\n",
        "try:\n    from ._fast import delta\nexcept ImportError:\n    from .time import delta\n",
        "from .time import delta\n\n\ndef delta(days):\n    return \"2\"\n",
        "from .time import delta\n\n\ndef use(new):\n    global delta\n    delta = new\n",
        "from .time import delta\n\n(delta := str)\n",
        "from .time import delta\n\nlocals()[\"delta\"] = str\n",
        "from .time import delta\n\nmatch str:\n    case delta:\n        pass\n",
        "from .time import delta\n\nglobals()[\"delta\"] = str\n",
        "def caller():\n    from .time import delta\n\n    return delta(1)\n",
    ] {
        let finding = delta_finding(http, TEST)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{http}");
    }
    Ok(())
}

#[test]
fn a_package_that_may_replace_the_module_is_not_followed() -> Result<(), String> {
    for (init, class) in [
        ("from . import http\n", ExposureClass::Exposed),
        ("from .http import delta\n", ExposureClass::Exposed),
        ("from .fake import http\n", ExposureClass::NoStaticPath),
        ("from .fake import *\n", ExposureClass::NoStaticPath),
        ("http = object()\n", ExposureClass::NoStaticPath),
        (
            "from . import http\n\nhttp.delta = str\n",
            ExposureClass::NoStaticPath,
        ),
        (
            "import sys\n\nfrom . import fake\n\nsys.modules[\"app.http\"] = fake\n",
            ExposureClass::NoStaticPath,
        ),
    ] {
        let finding = analyze_one_line(
            "importing-module-package",
            &[
                ("app/__init__.py", init),
                ("app/time.py", TIME),
                ("app/fake.py", "class http:\n    delta = str\n"),
                ("app/http.py", "from .time import delta\n"),
                ("tests/test_http.py", TEST),
            ],
            "app/time.py",
            2,
        )?;
        assert_eq!(finding.class, class, "{init}");
    }
    Ok(())
}

#[test]
fn a_name_another_module_writes_on_an_object_is_not_followed() -> Result<(), String> {
    for (extra, class) in [
        (
            "from . import http\n\nhttp.delta = str\n",
            ExposureClass::NoStaticPath,
        ),
        (
            "from . import http as h\n\nh.delta, h.other = str, 1\n",
            ExposureClass::NoStaticPath,
        ),
        (
            "from . import http\n\nsetattr(http, \"delta\", str)\n",
            ExposureClass::NoStaticPath,
        ),
        // A call with a keyword, a comparison and an instance attribute write
        // nothing on the module.
        (
            "from . import http\n\nvalue = http.delta(minutes=1)\nsame = http.delta == value\n\n\nclass Box:\n    def __init__(self):\n        self.delta = 1\n",
            ExposureClass::Exposed,
        ),
    ] {
        let finding = analyze_one_line(
            "importing-module-written",
            &[
                ("app/__init__.py", ""),
                ("app/time.py", TIME),
                ("app/extra.py", extra),
                ("app/http.py", "from .time import delta\n"),
                ("tests/test_http.py", TEST),
            ],
            "app/time.py",
            2,
        )?;
        assert_eq!(finding.class, class, "{extra}");
    }
    Ok(())
}

#[test]
fn a_name_the_owner_file_or_the_test_binds_twice_is_not_followed() -> Result<(), String> {
    let twice = format!("{TIME}\n\ndelta = str\n");
    let two_imports = TEST.replace(
        "from app import http\n",
        "from app import http\nfrom app import fake as http\n",
    );
    for (time, test) in [(twice.as_str(), TEST), (TIME, two_imports.as_str())] {
        let finding = analyze_one_line(
            "importing-module-twice",
            &[
                ("app/__init__.py", ""),
                ("app/time.py", time),
                ("app/fake.py", "def delta(days):\n    return \"2\"\n"),
                ("app/http.py", "from .time import delta\n"),
                ("tests/test_http.py", test),
            ],
            "app/time.py",
            2,
        )?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{time}{test}");
    }
    Ok(())
}

#[test]
fn a_method_is_reached_through_the_class_the_module_imports() -> Result<(), String> {
    for test in [
        "from app import http\n\n\ndef test_write():\n    out = []\n    msg = http.Writer(out)\n    msg.write(1)\n    assert out == [3]\n",
        "from app.http import Writer\n\n\ndef test_write():\n    out = []\n    msg = Writer(out)\n    msg.write(1)\n    assert out == [3]\n",
    ] {
        let finding = analyze_one_line(
            "importing-module-class",
            &[
                ("app/__init__.py", ""),
                ("app/writer.py", WRITER),
                ("app/http.py", "from .writer import Writer\n"),
                ("tests/test_http.py", test),
            ],
            "app/writer.py",
            6,
        )?;
        assert_ne!(finding.class, ExposureClass::NoStaticPath, "{test}");
        assert_ne!(finding.class, ExposureClass::Exposed, "{test}");
        assert_eq!(related_names(&finding), ["test_write"]);
    }
    Ok(())
}
