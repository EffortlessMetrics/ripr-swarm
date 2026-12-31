#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! #19942: a method owner whose method, class export or a special method is
//! replaced where its module or package is imported.

use super::super::module_parse::uncached_module_parses;
use super::super::owners_tests::extract_owners;
use super::mark_replaced_method_owners;
use std::path::Path;

const CLASS: &str = "class Shop:\n    def is_open(self) -> bool:\n        return True\n";

/// `replaced_at_import` of `Shop.is_open` in `pkg/shop.py` holding `source`,
/// with `inits` as the other readable files.
fn replaced(source: &str, inits: &[(&str, &str)], in_scope: bool) -> Result<bool, String> {
    let file = Path::new("pkg/shop.py");
    let mut owners = extract_owners(file, source);
    mark_replaced_method_owners(
        &mut owners,
        |_| in_scope,
        |path| {
            if path == file {
                Some(source)
            } else {
                inits
                    .iter()
                    .find(|(name, _)| Path::new(name) == path)
                    .map(|(_, text)| *text)
            }
        },
    );
    owners
        .iter()
        .find(|owner| owner.qualified_name == "Shop.is_open")
        .map(|owner| owner.class_facts.replaced_at_import)
        .ok_or_else(|| format!("fixture must hold `Shop.is_open`:\n{source}"))
}

#[test]
fn a_plain_class_is_not_replaced() -> Result<(), String> {
    assert!(!replaced(CLASS, &[], true)?);
    // The class's own methods, an instance attribute and an unrelated class
    // attribute leave the method in place.
    for tail in [
        "    def __init__(self):\n        self.at = 1\n",
        "\n\nShop.label = \"main\"\n",
        "\n\nclass Other:\n    pass\n\n\nOther.is_closed = lambda self: False\n",
    ] {
        assert!(!replaced(&format!("{CLASS}{tail}"), &[], true)?, "{tail}");
    }
    // A parameter or local named like the method, and a wrapper that copies
    // a descriptive dunder, replace nothing.
    for tail in [
        "    def rename(self, is_open):\n        is_open = not is_open\n        return is_open\n",
        "\n\ndef wrap(target):\n    def inner():\n        return target()\n    inner.__name__ = target.__name__\n    inner.__doc__ = target.__doc__\n    return inner\n",
    ] {
        assert!(!replaced(&format!("{CLASS}{tail}"), &[], true)?, "{tail}");
    }
    // A plain base class of this module, or an imported one, is not a route.
    let based = format!(
        "class Base:\n    label = 1\n\n\n{}",
        CLASS.replace("class Shop:", "class Shop(Base):")
    );
    assert!(!replaced(&based, &[], true)?);
    let imported = format!(
        "from abc import ABC\n\n\n{}",
        CLASS.replace("class Shop:", "class Shop(ABC):")
    );
    assert!(!replaced(&imported, &[], true)?);
    let builtin = CLASS.replace("class Shop:", "class Shop(ValueError):");
    assert!(!replaced(&builtin, &[], true)?);
    let attribute = format!("import helper\n\n\n@helper.register\n{CLASS}");
    assert!(!replaced(&attribute, &[], true)?);
    // A decorator the module only imports is not read.
    let decorated = format!("from dataclasses import dataclass\n\n\n@dataclass\n{CLASS}");
    assert!(!replaced(&decorated, &[], true)?);
    // Making instances callable changes no lookup, and `@overload` stubs
    // before the definition are rebound by it.
    assert!(!replaced(
        &format!("{CLASS}    def __call__(self):\n        return None\n"),
        &[],
        true
    )?);
    let overloaded = "from typing import overload\n\n\nclass Shop:\n    @overload\n    def is_open(self) -> bool: ...\n    @overload\n    def is_open(self, day: int) -> bool: ...\n    def is_open(self, day=None) -> bool:\n        return True\n";
    assert!(!replaced(overloaded, &[], true)?);
    assert!(!replaced(
        &overloaded.replace("    def ", "    async def "),
        &[],
        true
    )?);
    // Building the class, reading it and naming it in an annotation hand
    // it to nothing that can write it.
    for tail in [
        "\n\nDEFAULT = Shop()\n\n\ndef same(other) -> bool:\n    return isinstance(other, Shop)\n",
        "\n\nfrom typing import Optional\n\n\ndef pick(shop: Optional[Shop]) -> Shop:\n    return shop or Shop()\n",
        "    label = frozenset([1])\n",
        // `patch` as a plain name, and `eval` as a method of something else.
        "    def bump(self, patch):\n        self.patch = patch\n        return self.model.eval()\n",
        "    \"\"\"Says whether is_open holds.\"\"\"\n",
    ] {
        assert!(!replaced(&format!("{CLASS}{tail}"), &[], true)?, "{tail}");
    }
    // A package initializer that imports the class and writes nothing to it.
    let init = [("pkg/__init__.py", "from .shop import Shop\n")];
    assert!(!replaced(CLASS, &init, true)?);
    Ok(())
}

#[test]
fn a_write_in_the_owner_module_replaces_the_method() -> Result<(), String> {
    for tail in [
        "\n\nShop.is_open = lambda self: False\n",
        "\n\ndef _new(cls):\n    return object()\n\n\nShop.__new__ = _new\n",
        "\n\nShop.__getattribute__ = lambda self, name: None\n",
        "\n\ndef patch():\n    Shop.is_open = lambda self: False\n",
        "\n\nAlias = Shop\nAlias.is_open = lambda self: False\n",
        "\n\ndel Shop.is_open\n",
        "\n\nsetattr(Shop, \"is_\" + \"open\", lambda self: False)\n",
        "    def retag(self):\n        self.__class__ = object\n",
        // An instance attribute shadows the method.
        "    def __init__(self):\n        self.is_open = lambda: False\n",
        "    def __init__(self):\n        self.__dict__[\"is_open\"] = lambda: False\n",
        "    def __init__(self):\n        vars(self)[\"is_open\"] = lambda: False\n",
        // The module's name for the class is bound again.
        "\n\nclass Sub(Shop):\n    def is_open(self) -> bool:\n        return False\n\n\nShop = Sub\n",
        "\n\nfrom other import Shop\n",
        "\n\nprint(Shop := object)\n",
        "\n\nglobals()[\"Shop\"] = object\n",
        "\n\nexec(\"Shop.is_\" + \"open = None\")\n",
        "\n\neval (\"setattr\")\n",
        "\n\nimport sys\n\nsys.modules[__name__].Shop = object\n",
        "\n\ndelattr(Shop, \"is_\" + \"open\")\n",
        "\n\nfrom unittest import mock\n\nmock.patch.object(Shop, \"is_\" + \"open\", None).start()\n",
        // The method named as data for a call that spells no writer.
        "\n\nfrom hook import apply\n\napply([Shop], \"is_open\")\n",
        "\n\npick = lambda name=\"is_open\": name\n",
        "\n\ndef late(name: \"is_open\" = 1):\n    return name\n",
        "\n\ndef route(name):\n    match name:\n        case 'is_open':\n            return 1\n",
        "\n\nNAME = \"is_\" \"open\"\n",
        "\n\nTABLE = {\"is_open\": None}\n",
        // Spellings a `name(` text match would miss.
        "\n\nsetattr (Shop, \"is_\" + \"open\", None)\n",
        "\n\nwrite = globals\nwrite()[\"Shop\"] = object\n",
        "\n\nlocals()[\"Shop\"] = object\n",
        "\n\nfrom sys import modules\n",
        "\n\nimport inspect\n\ninspect.currentframe().f_globals[\"Shop\"] = object\n",
    ] {
        assert!(replaced(&format!("{CLASS}{tail}"), &[], true)?, "{tail}");
    }
    Ok(())
}

#[test]
fn a_class_built_by_the_modules_own_code_is_replaced() -> Result<(), String> {
    let body = "    def is_open(self) -> bool:\n        return True\n";
    for head in [
        "def swap(cls):\n    return object\n\n\n@swap\nclass Shop:\n",
        "def swap(flag):\n    return lambda cls: object\n\n\n@swap(True)\nclass Shop:\n",
        "@(lambda cls: object)\nclass Shop:\n",
        "class Meta(type):\n    def __call__(cls):\n        return object()\n\n\nclass Shop(metaclass=Meta):\n",
        // An imported decorator name the module binds again.
        "from dataclasses import dataclass\n\ndataclass = lambda cls: object\n\n\n@dataclass\nclass Shop:\n",
    ] {
        assert!(replaced(&format!("{head}{body}"), &[], true)?, "{head}");
    }
    // A base class this module defines decides what the class builds.
    for base in [
        "class Base:\n    def __new__(cls):\n        return object()\n",
        "class Base:\n    def __getattribute__(self, name):\n        return None\n",
        "class Meta(type):\n    pass\n\n\nclass Base(metaclass=Meta):\n    pass\n",
        "class Root:\n    def __init_subclass__(cls):\n        pass\n\n\nclass Base(Root):\n    pass\n",
    ] {
        let source = format!("{base}\n\nclass Shop(Base):\n{body}");
        assert!(replaced(&source, &[], true)?, "{base}");
    }
    // The class's own body rebinds the method or hooks construction.
    for tail in [
        "    is_open = None\n",
        "    def __new__(cls):\n        return object()\n",
        "    if True:\n        def is_open(self):\n            return False\n",
    ] {
        assert!(replaced(&format!("{CLASS}{tail}"), &[], true)?, "{tail}");
    }
    // A decorator reached through an imported module this module patches.
    let patched =
        format!("import helper\n\nhelper.swap = lambda cls: object\n\n\n@helper.swap\n{CLASS}");
    assert!(replaced(&patched, &[], true)?);
    // A dunder written on the metaclass, with no class keyword read.
    let meta = format!(
        "class Meta(type):\n    pass\n\n\n{CLASS}\n\nMeta.__call__ = lambda cls: object()\n"
    );
    assert!(replaced(&meta, &[], true)?);
    Ok(())
}

#[test]
fn a_package_initializer_can_replace_the_method() -> Result<(), String> {
    for init in [
        "from .shop import Shop\n\nShop.is_open = lambda self: \"yes\"\n",
        "from . import shop\n\nshop.Shop = object\n",
        "from .shop import Shop\n\nShop.__new__ = lambda cls: object()\n",
        "from .shop import Shop\n\nglobals()[\"Shop\"] = object\n",
        // Not Python: what it does on import is unknown.
        "def (:\n",
    ] {
        assert!(
            replaced(CLASS, &[("pkg/__init__.py", init)], true)?,
            "{init}"
        );
    }
    Ok(())
}

#[test]
fn a_comprehension_target_is_a_write() -> Result<(), String> {
    for tail in [
        "\n\n[0 for Shop.is_open in [lambda self: False]]\n",
        "\n\n{0 for Shop.is_open, _ in [(None, 1)]}\n",
        "\n\ndef patch():\n    return {0: 0 for _ in [1] for Shop.is_open in [None]}\n",
        "\n\nlist(0 for Shop.is_open in [None])\n",
        // In a lambda default and in a parameter annotation.
        "\n\nkeep = lambda rows=[0 for Shop.is_open in [None]]: rows\n",
        "\n\ndef late(row: [0 for Shop.is_open in [None]] = 1):\n    return row\n",
    ] {
        assert!(replaced(&format!("{CLASS}{tail}"), &[], true)?, "{tail}");
    }
    // A comprehension over plain names writes nothing.
    let plain = format!("{CLASS}\n\nROWS = [row for row in range(3)]\n");
    assert!(!replaced(&plain, &[], true)?);
    // The method's name as adjacent literals in a parameter annotation, an
    // `except` type and a `case` guard is text; a bytes literal is not.
    for tail in [
        "\n\ndef late(name: \"is_\" \"open\" = 1):\n    return name\n",
        "\n\ntry:\n    pass\nexcept (\"is_\" \"open\"):\n    pass\n",
        "\n\nmatch 1:\n    case 1 if \"is_\" \"open\":\n        pass\n",
    ] {
        assert!(replaced(&format!("{CLASS}{tail}"), &[], true)?, "{tail}");
    }
    for tail in [
        "\n\nNAME = b\"is_open\"\n",
        "\n\nNAME = br\"is_open\"\n",
        "\n\nNAME = Rb'is_open'\n",
        "\n\ndef late(name: \"is_\" \"closed\" = 1):\n    return name\n",
    ] {
        assert!(!replaced(&format!("{CLASS}{tail}"), &[], true)?, "{tail}");
    }
    Ok(())
}

#[test]
fn another_workspace_module_can_replace_the_method() -> Result<(), String> {
    let importing = format!("{CLASS}\n\nimport patcher\n");
    for patcher in [
        "import shop\n\nshop.Shop.is_open = lambda self: False\n",
        "import shop\n\nsetattr(shop.Shop, \"is_\" + \"open\", None)\n",
        "import sys\n\nfor loaded in sys.modules.values():\n    setattr(loaded, \"x\", 1)\n",
        "class Tag:\n    def __set_name__(self, owner, name):\n        owner.is_open = lambda self: False\n",
        // The class's export, or a special method of the named class.
        "import shop\n\nshop.Shop = object\n",
        "import shop\n\nshop.Shop.__new__ = lambda cls: object()\n",
    ] {
        let files = [("pkg/patcher.py", patcher)];
        assert!(replaced(&importing, &files, true)?, "{patcher}");
    }
    // The same file, never imported, and a writer word that names nothing of
    // the owner, replace nothing.
    let files = [(
        "pkg/patcher.py",
        "import shop\n\nshop.Shop.is_open = lambda self: False\n",
    )];
    assert!(!replaced(CLASS, &files, true)?);
    // `modules` alone is a read; with another writer word it is a reach.
    let reads = [(
        "pkg/patcher.py",
        "import sys\n\nHAS = sys.modules.get(\"numpy\")\n",
    )];
    assert!(!replaced(&importing, &reads, true)?);
    let unrelated = [(
        "pkg/patcher.py",
        "class Bag:\n    def fill(self, rows):\n        for key, value in rows:\n            setattr(self, key, value)\n",
    )];
    assert!(!replaced(&importing, &unrelated, true)?);
    // A special method written on a class of another name is not this one's.
    let other = [(
        "pkg/patcher.py",
        "class Bag:\n    pass\n\n\nBag.__eq__ = lambda self, other: True\n",
    )];
    assert!(!replaced(&importing, &other, true)?);
    // Reached through the package initializer and a relative import, two
    // imports deep.
    let files = [
        ("pkg/__init__.py", "from . import wiring\n"),
        ("pkg/wiring.py", "from .deep import patcher\n"),
        (
            "pkg/deep/patcher.py",
            "from ..shop import Shop\n\nShop.is_open = None\n",
        ),
    ];
    assert!(replaced(CLASS, &files, true)?);
    Ok(())
}

#[test]
fn a_class_handed_to_a_workspace_call_is_replaced() -> Result<(), String> {
    let hook = [("pkg/hook.py", "def apply(cls):\n    return cls\n")];
    for (head, tail) in [
        ("from .hook import apply\n\n\n", "\n\napply(Shop)\n"),
        ("from . import hook\n\n\n", "\n\nhook.apply(model=[Shop])\n"),
        ("import hook\n\n\n", "\n\nhook.registry().add(Shop)\n"),
        (
            "import hook as tools\n\n\n",
            "\n\nAlias = Shop\ntools.apply(Alias)\n",
        ),
        (
            "",
            "\n\ndef wire():\n    from .hook import apply\n    apply(Shop)\n",
        ),
        (
            "from .hook import apply\n\n\n",
            "\n\npick = lambda found=apply(Shop): found\n",
        ),
        // In an `except` clause's type and in a `case` guard.
        (
            "from .hook import apply\n\n\n",
            "\n\ntry:\n    pass\nexcept apply(Shop):\n    pass\n",
        ),
        (
            "from .hook import apply\n\n\n",
            "\n\nmatch 1:\n    case 1 if apply(Shop):\n        pass\n",
        ),
        // In the default of a lambda that is itself the argument.
        (
            "from .hook import apply\n\n\n",
            "\n\napply(lambda found=Shop: found)\n",
        ),
        // In a parameter annotation, and in a lambda default inside a guard.
        (
            "from .hook import apply\n\n\n",
            "\n\ndef keep(row: apply(Shop) = None):\n    return row\n",
        ),
        (
            "from .hook import apply\n\n\n",
            "\n\nmatch 1:\n    case 1 if (lambda found=apply(Shop): found):\n        pass\n",
        ),
    ] {
        let source = format!("{head}{CLASS}{tail}");
        assert!(replaced(&source, &hook, true)?, "{head}{tail}");
    }
    // The package initializer hands it over.
    let init = [
        ("pkg/hook.py", "def apply(cls):\n    return cls\n"),
        (
            "pkg/__init__.py",
            "from .shop import Shop\nfrom .hook import apply\n\napply(Shop)\n",
        ),
    ];
    assert!(replaced(CLASS, &init, true)?);
    // The class at the end of a dotted path, and a star-imported callee.
    for init in [
        "from . import hook, shop\n\nhook.apply(shop.Shop)\n",
        "from . import shop as stock\nfrom .hook import apply\n\napply(stock.Shop)\n",
        "from .shop import Shop\nfrom .hook import *\n\napply(Shop)\n",
        "from .shop import Shop\nfrom .hook import *\n\n(apply if Shop else print)(Shop)\n",
    ] {
        let files = [
            ("pkg/hook.py", "def apply(cls):\n    return cls\n"),
            ("pkg/__init__.py", init),
        ];
        assert!(replaced(CLASS, &files, true)?, "{init}");
    }
    // A callee from outside the workspace or of this module, and a workspace
    // call that is not handed the class, replace nothing.
    for (head, tail) in [
        (
            "import logging\n\n\n",
            "\n\nlogging.getLogger(__name__).debug(\"%s\", Shop)\n",
        ),
        ("", "\n\ndef keep(cls):\n    return cls\n\n\nkeep(Shop)\n"),
        (
            "from .hook import apply\n\n\n",
            "\n\nLIMIT = apply(3)\nDEFAULT = Shop()\n",
        ),
    ] {
        let source = format!("{head}{CLASS}{tail}");
        assert!(!replaced(&source, &hook, true)?, "{head}{tail}");
    }
    Ok(())
}

#[test]
fn a_workspace_base_or_decorator_is_followed() -> Result<(), String> {
    let based = format!(
        "from .base import Base\n\n\n{}",
        CLASS.replace("class Shop:", "class Shop(Base):")
    );
    let plain = [("pkg/base.py", "class Base:\n    label = 1\n")];
    assert!(!replaced(&based, &plain, true)?);
    for base in [
        "class Base:\n    def __init_subclass__(cls):\n        cls.label = 2\n",
        "class Base:\n    def __new__(cls):\n        return object()\n",
        "class Base:\n    def __getattribute__(self, name):\n        return None\n",
        "class Meta(type):\n    pass\n\n\nclass Base(metaclass=Meta):\n    pass\n",
        "class Base:\n    pass\n\n\nBase.__init_subclass__ = classmethod(lambda cls: None)\n",
        // A re-export of a base that hooks construction.
        "from .root import Base\n",
        "def (:\n",
    ] {
        let files = [
            ("pkg/base.py", base),
            (
                "pkg/root.py",
                "class Base:\n    def __new__(cls):\n        return object()\n",
            ),
        ];
        assert!(replaced(&based, &files, true)?, "{base}");
    }
    // A decorator from a workspace module may return any class.
    let decorated = format!("from .tools import wrap\n\n\n@wrap\n{CLASS}");
    let tools = [("pkg/tools.py", "def wrap(cls):\n    return cls\n")];
    assert!(replaced(&decorated, &tools, true)?);
    Ok(())
}

#[test]
fn only_owners_in_scope_are_read() -> Result<(), String> {
    let source = format!("{CLASS}\n\nShop.is_open = lambda self: False\n");
    assert!(replaced(&source, &[], true)?);
    assert!(!replaced(&source, &[], false)?);
    Ok(())
}

#[test]
fn an_owner_in_a_top_level_initializer_has_no_module_name_to_match() -> Result<(), String> {
    // `__init__.py` at the root has no module name; an unrelated writer word
    // in a file it imports must not count as naming the owner.
    let file = Path::new("__init__.py");
    let source = format!("{CLASS}\n\nimport patcher\n");
    let replaced = |patcher: &'static str| {
        let mut owners = extract_owners(file, &source);
        mark_replaced_method_owners(
            &mut owners,
            |_| true,
            |path| {
                if path == file {
                    Some(source.as_str())
                } else if path == Path::new("patcher.py") {
                    Some(patcher)
                } else {
                    None
                }
            },
        );
        owners
            .iter()
            .find(|owner| owner.qualified_name == "Shop.is_open")
            .map(|owner| owner.class_facts.replaced_at_import)
            .ok_or_else(|| "fixture must hold `Shop.is_open`".to_string())
    };
    assert!(!replaced(
        "class Bag:\n    def fill(self, rows):\n        for key, value in rows:\n            setattr(self, key, value)\n"
    )?);
    assert!(replaced(
        "def wire(target):\n    setattr(target, \"Shop\", None)\n"
    )?);
    Ok(())
}

/// #20592: the files a class's module imports are parsed on the workers.
#[test]
fn the_files_a_module_imports_are_parsed_on_the_workers() -> Result<(), String> {
    let file = Path::new("shop.py");
    let imports: String = (0..12).map(|index| format!("import m{index}\n")).collect();
    let source = format!("{imports}\n\n{CLASS}");
    let modules: Vec<(String, String)> = (0..12)
        .map(|index| {
            let patch = if index == 11 {
                "import shop\nshop.Shop.is_open = None\n".to_string()
            } else {
                format!("x = {index}\n")
            };
            (format!("m{index}.py"), patch)
        })
        .collect();
    let mut owners = extract_owners(file, &source);
    let before = uncached_module_parses();
    mark_replaced_method_owners(
        &mut owners,
        |_| true,
        |path| {
            if path == file {
                return Some(source.as_str());
            }
            modules
                .iter()
                .find(|(name, _)| Path::new(name) == path)
                .map(|(_, text)| text.as_str())
        },
    );
    let parses = uncached_module_parses() - before;
    assert!(
        parses <= 1,
        "the calling thread parsed {parses} files itself"
    );
    // The last file read replaces the method, so all were read.
    let replaced = owners
        .iter()
        .find(|owner| owner.qualified_name == "Shop.is_open")
        .map(|owner| owner.class_facts.replaced_at_import);
    assert_eq!(replaced, Some(true));
    Ok(())
}
