#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::super::super::source_facts::parse_module_result;
use super::super::{
    HANDED_OVER_LOOKBACK, hands_over_collapsed_steps, module_route_clients,
    reset_hands_over_collapsed_steps, test_only_hands_over,
};
use rustpython_parser::ast::{Mod, Stmt};
use std::path::Path;

fn statements(source: &str) -> Result<Vec<Stmt>, String> {
    let module = parse_module_result(Path::new("tests/test_a.py"), source)?;
    match module {
        Mod::Module(module) => Ok(module.body),
        _ => Err("expected a module".to_string()),
    }
}

#[test]
fn dependency_overrides_and_client_arguments_count_as_handed_over() -> Result<(), String> {
    let handed = "client = TestClient(app)\napp.dependency_overrides[fn] = stub\n";
    assert!(test_only_hands_over(handed, "app"));
    let handed = "client = TestClient(app=app)\n";
    assert!(test_only_hands_over(handed, "app"));
    let not_handed = "client = TestClient(app)\napp.router = other\n";
    assert!(!test_only_hands_over(not_handed, "app"));
    let attribute = "client = TestClient(app)\nholder.app.run()\n";
    assert!(!test_only_hands_over(attribute, "app"));
    Ok(())
}

#[test]
fn keyword_forms_stay_handed_over() -> Result<(), String> {
    assert!(test_only_hands_over(
        "TestClient(\n    app=other,\n)\n",
        "app"
    ));
    assert!(test_only_hands_over(
        "AsyncClient(transport=ASGITransport(app=other))\n",
        "app"
    ));
    Ok(())
}

#[test]
fn many_spellings_stay_bounded_and_share_one_answer_per_name() -> Result<(), String> {
    let mut source = String::from(
        "from fastapi.testclient import TestClient\nfrom app.main import app\nclient = TestClient(app)\n",
    );
    for index in 0..4_000 {
        source.push_str(&format!("def test_{index}():\n    app.dependency_overrides.clear()\n    app.dependency_overrides[object] = stub\n    app.dependency_overrides.clear()\n"));
    }
    reset_hands_over_collapsed_steps();
    let body = statements(&source)?;
    let clients = module_route_clients(&source, &body);
    if clients.len() != 1 {
        return Err(format!("expected one module client, got {clients:?}"));
    }
    let steps = hands_over_collapsed_steps();
    let spellings = 1 + 4_000usize.saturating_mul(3);
    let ceiling = spellings.saturating_mul(HANDED_OVER_LOOKBACK);
    if steps > ceiling {
        return Err(format!(
            "only_hands_over scanned {steps} non-whitespace characters before app spellings, expected at most {ceiling}"
        ));
    }
    Ok(())
}

#[test]
fn module_client_filtering_stays_linear_on_many_tests() {
    crate::testing::scale::assert_growth_within(
        "module_route_clients dependency_overrides",
        800,
        1_600,
        3,
        |tests| {
            let mut source = String::from(
                "from fastapi.testclient import TestClient\nfrom app.main import app\nclient = TestClient(app)\n",
            );
            for index in 0..tests {
                source.push_str(&format!(
                    "def test_{index}():\n    app.dependency_overrides.clear()\n    client.get('/x')\n"
                ));
            }
            if let Ok(body) = statements(&source) {
                let clients = module_route_clients(&source, &body);
                assert_eq!(clients.len(), 1);
            }
        },
    );
}
