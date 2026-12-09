use super::*;

#[test]
fn literal_loads_are_not_computed() {
    for source in [
        "const m = await import('./fixtures/a')\n",
        "const m = await import(\"./fixtures/a\")\n",
        "const m = await import(`./fixtures/a`)\n",
        "const m = require('./a')\nconst n = require( \"./b\" )\n",
        "const m = await import('./a', { with: { type: 'json' } })\n",
        "import { a } from './a'\nexport * from './b'\n",
        "const x = obj.import(name)\nconst y = myrequire(name)\n",
    ] {
        assert_eq!(computed_load_line(source), None, "{source}");
    }
}

#[test]
fn computed_loads_report_their_line() {
    let rows = [
        (
            "const a = 1\nconst m = await import(resolve(dir, name))\n",
            2,
        ),
        ("const m = require(path)\n", 1),
        ("\n\nconst m = await import(`./fixtures/${name}`)\n", 3),
        ("const m = await import('./a' + name)\n", 1),
        ("const m = await import(\n  file\n)\n", 1),
        // The earliest computed load wins across keywords.
        (
            "const m = require(path)\n\nconst n = await import(file)\n",
            1,
        ),
    ];
    for (source, line) in rows {
        assert_eq!(computed_load_line(source), Some(line), "{source}");
    }
}

fn path(text: &str) -> PathBuf {
    PathBuf::from(text)
}

#[test]
fn only_modules_under_a_nested_loader_directory_are_in_scope() {
    let loader = path("test/index.test.ts");
    let fixture = path("test/validation/size/a.ts");
    let outside = path("src/other.ts");
    let loader_source =
        "const names = fs.readdirSync(dir)\nconst m = await import(resolve(dir, name))\n";
    let fixture_source = "import { size } from '../../../src'\nexport const Struct = size(1)\n";
    let reach = ComputedLoadReach::build(
        [(&loader, loader_source)],
        [
            (&loader, loader_source),
            (&fixture, fixture_source),
            (&outside, "import { size } from './s'\n"),
        ],
    );
    assert_eq!(reach.modules.len(), 1);
    assert_eq!(reach.modules[0].file, fixture);
    assert_eq!(
        reach.modules[0]
            .imports
            .first()
            .and_then(|import| import.imported.as_deref()),
        Some("size")
    );
    assert_eq!(reach.loads[0].line, 2);
}

#[test]
fn a_root_loader_or_a_literal_loader_puts_nothing_in_scope() {
    let fixture = path("test/fixtures/a.ts");
    let fixture_source = "import { size } from '../../src'\n";
    let root_loader = path("index.test.ts");
    let reach = ComputedLoadReach::build(
        [(&root_loader, "fs.readdirSync(d)\nconst m = require(name)\n")],
        [(&fixture, fixture_source)],
    );
    assert!(reach.is_empty());
    let literal_loader = path("test/index.test.ts");
    let reach = ComputedLoadReach::build(
        [(
            &literal_loader,
            "fs.readdirSync(d)\nconst m = await import('./fixtures/a')\n",
        )],
        [(&fixture, fixture_source)],
    );
    assert!(reach.is_empty());
}

#[test]
fn too_many_candidate_modules_put_nothing_in_scope() {
    let loader = path("test/index.test.ts");
    let files: Vec<PathBuf> = (0..=MAX_COMPUTED_LOAD_MODULES)
        .map(|index| PathBuf::from(format!("test/fixtures/f{index}.ts")))
        .collect();
    let reach = ComputedLoadReach::build(
        [(&loader, "fs.readdirSync(d)\nconst m = require(name)\n")],
        files
            .iter()
            .map(|file| (file, "import { a } from '../../src'\n")),
    );
    assert!(reach.is_empty());
}

#[test]
fn a_computed_load_without_a_file_listing_puts_nothing_in_scope() {
    let loader = path("test/index.test.ts");
    let fixture = path("test/fixtures/a.ts");
    let reach = ComputedLoadReach::build(
        [(&loader, "const m = require(name)\n")],
        [(&fixture, "import { size } from '../../src'\n")],
    );
    assert!(reach.is_empty());
    let reach = ComputedLoadReach::build(
        [(
            &loader,
            "const names = fs.readdirSync(d)\nconst m = require(name)\n",
        )],
        [(&fixture, "import { size } from '../../src'\n")],
    );
    assert!(!reach.is_empty());
}
