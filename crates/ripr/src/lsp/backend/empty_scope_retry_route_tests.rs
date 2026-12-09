#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "lsp"))]
use super::*;

/// The route must name only base settings the server accepts: the
/// `baseRef` session option (VS Code `ripr.baseRef`). Following a route
/// to a `ripr.toml` key the config owner rejects would pause analysis.
#[test]
fn empty_scope_retry_route_names_only_accepted_base_settings() -> Result<(), String> {
    let rejected = crate::config::parse_config_diagnostic("[lsp]\nbase_ref = \"main\"\n");
    if rejected.is_ok() {
        return Err("ripr.toml now accepts [lsp] base_ref; revisit the route".to_string());
    }
    let route = EMPTY_SCOPE_LSP_RETRY_ROUTE;
    if route.contains("base_ref") || route.contains("ripr.toml") {
        return Err(format!("route names a rejected ripr.toml key: {route}"));
    }
    if !route.contains("`baseRef`") || !route.contains("`ripr.baseRef`") {
        return Err(format!(
            "route must name the accepted base settings: {route}"
        ));
    }
    let mut options = serde_json::Map::new();
    options.insert("baseRef".to_string(), serde_json::json!("origin/release"));
    let mut config = LspAnalysisConfig::default();
    super::super::config::apply_session_options(&mut config, &options)?;
    if config.base_ref.as_deref() != Some("origin/release") {
        return Err(format!("baseRef must set the base: {:?}", config.base_ref));
    }
    Ok(())
}
