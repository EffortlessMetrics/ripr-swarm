pub(crate) fn check_static_language() -> Result<(), String> {
    repo_policy::static_language::check_static_language_impl()
}
