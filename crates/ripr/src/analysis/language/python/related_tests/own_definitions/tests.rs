#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::{FileDefinitions, own_definitions};
use crate::analysis::language::python::module_parse::uncached_module_parses;
use crate::analysis::language::python::owners_tests::extract_owners;
use std::path::Path;

fn stands_alone(source: &str) -> bool {
    FileDefinitions::read(Path::new("tests/helpers.py"), source)
        .is_some_and(|file| file.stands_alone("quote"))
}

#[test]
fn a_function_that_reads_only_its_own_file_stands_alone() {
    for source in [
        "def quote(total):\n    return total + 1\n",
        "def quote(names):\n    return int(any(name.startswith('x') for name in names))\n",
        // Another function of the file uses the workspace.
        "from pkg.app import Client\n\ndef post():\n    return Client()\n\ndef quote(total):\n    return total + 1\n",
        "RATE = 2\n\ndef double(n):\n    return n * RATE\n\ndef quote(total):\n    def twice():\n        return double(total)\n    return f'{twice()}'\n",
        // The module of the issue (pre-commit-hooks).
        "from __future__ import annotations\n\nimport argparse\nimport os.path\nimport re\nfrom collections.abc import Sequence\n\n\ndef quote(argv: Sequence[str] | None = None) -> int:\n    parser = argparse.ArgumentParser()\n    parser.add_argument('filenames', nargs='*')\n    group = parser.add_mutually_exclusive_group()\n    group.add_argument('--django', default='a')\n    args = parser.parse_args(argv)\n    retv = 0\n    reg = args.pattern\n    for filename in args.filenames:\n        base = os.path.basename(filename)\n        if not re.match(reg, base) and base != '__init__.py':\n            retv = 1\n            print(f'{filename} does not match {reg}')\n    return retv\n\n\nif __name__ == '__main__':\n    raise SystemExit(quote())\n",
    ] {
        assert!(stands_alone(source), "{source}");
    }
}

#[test]
fn a_function_that_may_hand_the_call_on_does_not_stand_alone() {
    for source in [
        "from pkg.app import Client\n\ndef quote(total):\n    return Client().post('/quote', total)\n",
        "from pkg.app import Client\n\nasync def quote(total):\n    async with Client() as client:\n        return await client.post('/quote', total)\n",
        "from pkg.cli import main\n\ndef quote(total):\n    return main(['quote', str(total)])\n",
        "import pkg.alpha as a\n\ndef quote(total):\n    return f'{a.quote(total)}'\n",
        "def quote(total):\n    from pkg.alpha import quote as real\n    return real(total)\n",
        // Through another definition of the file.
        "from pkg.app import Client\n\nCLIENT = Client()\n\ndef quote(total):\n    return CLIENT.post('/quote', total)\n",
        "from pkg.app import Client\n\ndef send(p, n):\n    return Client().post(p, n)\n\ndef quote(total):\n    return send('/quote', total)\n",
        // The caller supplies what runs.
        "def quote(client, total):\n    return client.post('/quote', total)\n",
        "def quote(client, total):\n    c = client\n    return c.post('/quote', total)\n",
        "def quote(run, total):\n    return run(['quote', total])\n",
        "def quote(app, total):\n    return app.routes['/quote'](total)\n",
        "def quote(run, totals):\n    return list(map(run, totals))\n",
        "def quote(run, totals):\n    return sorted(totals, key=run)\n",
        // Another function replaces what it calls.
        "def add(n):\n    return n + 1\n\nimpl = add\n\ndef use(new):\n    global impl\n    impl = new\n\ndef quote(total):\n    return impl(total)\n",
        // Names or programs that cannot be read here.
        "from pkg.alpha import *\n\ndef quote(total):\n    return total\n",
        "def quote(total):\n    return real(total)\n",
        "import importlib\n\ndef quote(total):\n    return importlib.import_module('pkg.alpha').quote(total)\n",
        "import subprocess\n\ndef quote(total):\n    return subprocess.check_output(['quote', str(total)])\n",
        "import os\n\ndef quote(total):\n    return os.popen(f'quote {total}').read()\n",
        "import sys\n\ndef quote(total):\n    return sys.modules['pkg.alpha'].quote(total)\n",
        "from .json import dumps\n\ndef quote(total):\n    return dumps(total)\n",
        // One of its two definitions is the owner.
        "try:\n    from pkg.alpha import quote\nexcept ImportError:\n    def quote(total):\n        return total\n",
        "def quote(total):\n    return total\n\nfrom pkg.alpha import quote as real\nquote = real\n",
    ] {
        assert!(!stands_alone(source), "{source}");
    }
}

#[test]
fn a_name_the_file_replaces_by_a_workspace_value_does_not_stand_alone() {
    let file = |change: &str| {
        format!(
            "import os\nfrom pkg.alpha import quote as base\n\nclass Kit:\n    @staticmethod\n    def go(x):\n        return x\n\n{change}\n\ndef quote(total):\n    return Kit.go(total) + len(os.sep)\n"
        )
    };
    for change in [
        "Kit.go = staticmethod(base)",
        "setattr(Kit, 'go', staticmethod(base))",
        "os.sep = base",
        "setattr(os, 'sep', base)",
        "k = Kit\nk.go = base",
        "Kit.__dict__['go'] = base",
        "if os.name:\n    Kit.go = base",
        "def swap(new):\n    Kit.go = new\n\nswap(base)",
        "def swap():\n    Kit.go = base",
        "def swap(new):\n    os.sep = new\n\ndef swap_all():\n    swap(base)\n\nswap_all()",
        "def swap(new):\n    def put(old):\n        Kit.go = new\n    return put\n\n@swap(base)\ndef other():\n    pass",
        "globals()['Kit'] = base",
        "del Kit.go\nregister(Kit)",
    ] {
        assert!(!stands_alone(&file(change)), "{change}");
    }
    for change in [
        "",
        "print(base(1))",
        "NAME = os.path.join('a', str(base(1)))",
        "Kit.go = staticmethod(abs)",
        "ROWS = {}\nROWS['a'] = 1",
        "class Client:\n    def __init__(self):\n        self.call = base\n        self.kind = Kit",
        "import pytest\n\n@pytest.fixture\ndef made():\n    return base(Kit)",
    ] {
        assert!(stands_alone(&file(change)), "{change}");
    }
}

#[test]
fn a_file_is_read_once_and_only_for_a_name_of_production() -> Result<(), String> {
    let production = extract_owners(Path::new("pkg/alpha.py"), "def quote(t):\n    return t\n");
    let source = |last: &str| {
        let tests: String = (0..50)
            .map(|index| format!("def test_{index}():\n    assert {index}\n\n"))
            .collect();
        format!("{tests}def {last}(t):\n    return t\n")
    };
    let (other, same) = (source("rate"), source("quote"));
    for (text, file, kept) in [
        (&other, "tests/test_a.py", vec![]),
        (&same, "tests/test_b.py", vec!["quote"]),
    ] {
        let functions = extract_owners(Path::new(file), text);
        assert!(functions.iter().any(|f| f.name == "test_49"), "{file}");
        let reads = std::cell::Cell::new(0);
        let parses = uncached_module_parses();
        let own = own_definitions(functions, &production, |_| {
            reads.set(reads.get() + 1);
            Some(text.as_str())
        });
        assert_eq!(
            own.iter().map(|owner| &owner.name).collect::<Vec<_>>(),
            kept
        );
        assert_eq!(reads.get(), kept.len(), "{file}");
        assert_eq!(uncached_module_parses(), parses, "{file}");
    }
    Ok(())
}
