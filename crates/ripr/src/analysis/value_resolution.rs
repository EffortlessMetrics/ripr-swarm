//! Resolve test argument expressions to literal values for
//! `analysis::test_grip_evidence::activate_evidence` (Campaign 5A,
//! `analysis/value-extraction-v2`).
//!
//! Before this module, `scalar_values` rejected every bare identifier
//! at the call site, so a test like:
//!
//! ```ignore
//! let threshold = 100;
//! discounted_total(threshold, threshold);
//! ```
//!
//! produced zero observed values and the seam classified as
//! `activation_unknown`. `ValueEnv` resolves identifiers through a
//! priority chain that stays purely syntactic - no symbol-table, no
//! HIR, no proc-macro expansion.
//!
//! Resolution priority for `analysis/value-extraction-v2`:
//!
//! 1. literal argument (`scalar_values` direct hit)
//! 2. `let IDENT = LITERAL;` in the same test body
//! 3. `#[case(LITERAL, ...)]` rstest parameter at a matching position
//! 4. `for (IDENT, ...) in [(LITERAL, ...), ...] { ... }` table-row binding
//! 5. `const NAME: T = LITERAL;` / `static NAME: T = LITERAL;` in the
//!    same source file
//! 6. `Some(L)` / `Err(L)` constructor unwrap (one level)
//! 7. `std::path::Path::new(L)` / `std::path::PathBuf::from(L)`,
//!    plus bare `Path::new(L)` / `PathBuf::from(L)` only when the
//!    test file syntactically imports those std path types without a
//!    same-file shadow
//! 8. shared-borrowed forms such as `&IDENT` / `&Path::new(L)`
//!    resolve one level into the same syntactic chain
//! 9. `let NAME = Type { field: LITERAL };` plus `NAME.field` in the
//!    same test body
//!
//! Builder method values (`.amount(100).threshold(100)`) are handled
//! by a separate scan in `extract_builder_facts`; they don't fit the
//! single-arg resolver shape, and they only count when the method name
//! aligns with seam/owner tokens.
//!
//! All scans strip `//` line comments and string-literal contents
//! before matching, mirroring the comment/string-stripping defense
//! `analysis/related-test-precision-v1` added for `import_path_affinity`.
//! Without that, a comment like `// let threshold = 999;` would
//! shadow the real binding.

use super::rust_index::{FileFactsView, RustIndex, TestSummary};
use super::seams::{RepoSeam, RequiredDiscriminator};
use crate::domain::ValueContext;
use crate::value_origins::LocatedValueFact as ValueFact;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Per-test value facts that do not depend on a specific seam. Built
/// once per indexed test and reused while classifying every seam.
/// Identifier and literal strings are interned on the file's
/// [`FileValueScan`] so tests in one file share one copy of `expected`
/// / `100` rather than one allocation each (#9494).
#[derive(Default)]
pub(crate) struct ValueEnvFacts {
    /// `IDENT -> LITERAL` from `let IDENT = LITERAL;` lines in the
    /// test body (single-test scope).
    let_bindings: BTreeMap<Arc<str>, Arc<str>>,
    /// Each row of `#[case(L, L, ...)]`. `case_param_names` carries
    /// the test fn's parameter names in source order so a positional
    /// IDENT can be looked up across cases.
    rstest_cases: Vec<Vec<Arc<str>>>,
    case_param_names: Vec<Arc<str>>,
    /// `IDENT -> [row0_value, row1_value, ...]` from table-driven
    /// `for (IDENT, ...) in [(L, ...), ...]` loops in the test body.
    table_bindings: BTreeMap<Arc<str>, Vec<Arc<str>>>,
    /// `NAME -> LITERAL` from `const NAME: T = LITERAL;` and
    /// `static NAME: T = LITERAL;` at the test's source-file top
    /// level (same-file scope). Shared with every other test in the file.
    module_constants: Arc<BTreeMap<Arc<str>, Arc<str>>>,
    /// `IDENT.field -> LITERAL` from same-test struct literals such as
    /// `let case = DiscountCase { amount: 100 };`, plus source-order
    /// invalidations so later shadows do not erase earlier safe calls.
    struct_field_bindings: BTreeMap<Arc<str>, StructFieldBinding>,
    struct_field_invalidations: BTreeMap<Arc<str>, Vec<SourcePosition>>,
    /// Direct `IDENT.field = VALUE` writes in the same test. The
    /// binding and write positions keep these facts local to the
    /// exact object, field, and owner-call ordering.
    field_assignments: BTreeMap<Arc<str>, BTreeMap<Arc<str>, Vec<FieldAssignmentBinding>>>,
    local_binding_positions: BTreeMap<Arc<str>, Vec<SourcePosition>>,
    field_assignment_invalidations: BTreeMap<Arc<str>, Vec<SourcePosition>>,
    /// Bare `Path::new(...)` / `PathBuf::from(...)` only count when
    /// the source file imports the std path type by that exact name
    /// and does not define a same-file shadow. Fully qualified std
    /// constructors do not need this.
    bare_std_path_imported: bool,
    bare_std_path_buf_imported: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct StructFieldBinding {
    position: SourcePosition,
    fields: BTreeMap<Arc<str>, Arc<str>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FieldAssignmentBinding {
    position: SourcePosition,
    values: Vec<Arc<str>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SourcePosition {
    line: usize,
    column: usize,
}

impl SourcePosition {
    fn at_or_before(self, other: Self) -> bool {
        self.line < other.line || (self.line == other.line && self.column <= other.column)
    }
}

/// Whole-file scans shared by every test in one file. Evidence builds this
/// once per file per pass: rebuilding it per test re-scanned large files
/// with many inline tests once for each of those tests.
#[derive(Default)]
pub(crate) struct FileValueScan {
    module_constants: Arc<BTreeMap<Arc<str>, Arc<str>>>,
    path_constructor_imports: PathConstructorImports,
    intern: Mutex<InternPool>,
}

/// Identifier and literal strings retained by one file's value facts.
/// Tests in that file intern through this pool so equal spellings share
/// one allocation for the rest of the evidence pass (#9494).
#[derive(Default)]
struct InternPool {
    strings: HashSet<Arc<str>>,
}

impl InternPool {
    fn intern(&mut self, s: impl AsRef<str>) -> Arc<str> {
        let s = s.as_ref();
        if let Some(existing) = self.strings.get(s) {
            return Arc::clone(existing);
        }
        let interned = Arc::<str>::from(s);
        self.strings.insert(Arc::clone(&interned));
        interned
    }

    fn intern_string_map(&mut self, map: BTreeMap<String, String>) -> BTreeMap<Arc<str>, Arc<str>> {
        map.into_iter()
            .map(|(key, value)| (self.intern(&key), self.intern(&value)))
            .collect()
    }

    fn intern_string_keys<V>(&mut self, map: BTreeMap<String, V>) -> BTreeMap<Arc<str>, V> {
        map.into_iter()
            .map(|(key, value)| (self.intern(&key), value))
            .collect()
    }

    fn intern_vec(&mut self, values: Vec<String>) -> Vec<Arc<str>> {
        values
            .into_iter()
            .map(|value| self.intern(&value))
            .collect()
    }

    fn intern_struct_bindings(
        &mut self,
        bindings: BTreeMap<String, StructFieldBinding>,
    ) -> BTreeMap<Arc<str>, StructFieldBinding> {
        bindings
            .into_iter()
            .map(|(key, binding)| {
                (
                    self.intern(&key),
                    StructFieldBinding {
                        position: binding.position,
                        fields: binding
                            .fields
                            .into_iter()
                            .map(|(field, value)| (self.intern(&field), self.intern(&value)))
                            .collect(),
                    },
                )
            })
            .collect()
    }

    fn intern_field_assignments(
        &mut self,
        assignments: BTreeMap<(String, String), Vec<FieldAssignmentBinding>>,
    ) -> BTreeMap<Arc<str>, BTreeMap<Arc<str>, Vec<FieldAssignmentBinding>>> {
        let mut out: BTreeMap<Arc<str>, BTreeMap<Arc<str>, Vec<FieldAssignmentBinding>>> =
            BTreeMap::new();
        for ((object, field), bindings) in assignments {
            let interned_bindings = bindings
                .into_iter()
                .map(|binding| FieldAssignmentBinding {
                    position: binding.position,
                    values: binding
                        .values
                        .into_iter()
                        .map(|value| self.intern(&value))
                        .collect(),
                })
                .collect();
            out.entry(self.intern(&object))
                .or_default()
                .insert(self.intern(&field), interned_bindings);
        }
        out
    }
}

impl FileValueScan {
    pub(crate) fn build(test: &TestSummary, index: &RustIndex) -> Self {
        file_facts_for(test, index)
            .map(|facts| {
                let mut intern = InternPool::default();
                let module_constants =
                    Arc::new(intern.intern_string_map(extract_module_constants(&facts.source)));
                Self {
                    module_constants,
                    path_constructor_imports: extract_path_constructor_imports(&facts.source),
                    intern: Mutex::new(intern),
                }
            })
            .unwrap_or_default()
    }

    fn intern_lock(&self) -> MutexGuard<'_, InternPool> {
        self.intern.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Distinct interned strings this file's value facts currently hold.
    #[cfg(test)]
    pub(crate) fn interned_string_count(&self) -> usize {
        self.intern_lock().strings.len()
    }
}

impl ValueEnvFacts {
    /// Whether both facts hold the same file-level constants allocation, so a
    /// file with many tests pays for its constants once, not once per test.
    #[cfg(test)]
    pub(crate) fn shares_module_constants_with(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.module_constants, &other.module_constants)
    }

    /// Whether both facts interned the same string for `ident`'s let-binding
    /// value, so two tests in one file share that literal's allocation.
    #[cfg(test)]
    pub(crate) fn shares_let_binding_value_with(&self, other: &Self, ident: &str) -> bool {
        match (self.let_bindings.get(ident), other.let_bindings.get(ident)) {
            (Some(left), Some(right)) => Arc::ptr_eq(left, right),
            _ => false,
        }
    }

    /// Whether both facts share the same interned object/field names for one
    /// field-assignment key.
    #[cfg(test)]
    pub(crate) fn shares_field_assignment_keys_with(
        &self,
        other: &Self,
        object: &str,
        field: &str,
    ) -> bool {
        match (
            self.field_assignments.get_key_value(object),
            other.field_assignments.get_key_value(object),
        ) {
            (Some((left_object, left_fields)), Some((right_object, right_fields))) => {
                if !Arc::ptr_eq(left_object, right_object) {
                    return false;
                }
                match (
                    left_fields.get_key_value(field),
                    right_fields.get_key_value(field),
                ) {
                    (Some((left_field, _)), Some((right_field, _))) => {
                        Arc::ptr_eq(left_field, right_field)
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    pub(crate) fn build(test: &TestSummary, file_scan: &FileValueScan, index: &RustIndex) -> Self {
        let body_clean = strip_comments_and_strings(&test.body);
        let raw_let_bindings = extract_let_bindings(&body_clean);
        let proptest_singleton = index.proptest_singleton_value(test);
        let (raw_rstest_cases, raw_case_param_names) = extract_rstest_cases(test);
        let test_param_names = extract_fn_param_names(&body_clean);
        let raw_table_bindings = extract_table_bindings(&body_clean);
        let module_constants = Arc::clone(&file_scan.module_constants);
        let path_constructor_imports = file_scan.path_constructor_imports;
        let (raw_struct_field_bindings, raw_struct_field_invalidations) =
            extract_struct_field_bindings(&body_clean, test.start_line, &test_param_names);
        let raw_local_binding_positions =
            extract_local_binding_positions(&body_clean, test.start_line);
        let raw_field_assignment_invalidations = field_assignment_invalidations(
            &body_clean,
            test.start_line,
            &test_param_names,
            &raw_local_binding_positions,
        );
        let raw_field_assignments =
            extract_field_assignments(&body_clean, test.start_line, &module_constants);

        let mut intern = file_scan.intern_lock();
        let mut let_bindings = intern.intern_string_map(raw_let_bindings);
        if let Some((name, value)) = proptest_singleton {
            // The closed property profile preserves the typed String binding
            // and admits no write/rebinding. Do not teach ordinary lexical
            // scans that a same-spelled String::new is necessarily standard.
            let_bindings.insert(intern.intern(name), intern.intern(value));
        }
        let rstest_cases = raw_rstest_cases
            .into_iter()
            .map(|row| intern.intern_vec(row))
            .collect();
        let case_param_names = intern.intern_vec(raw_case_param_names);
        let table_bindings = raw_table_bindings
            .into_iter()
            .map(|(key, values)| (intern.intern(&key), intern.intern_vec(values)))
            .collect();
        let struct_field_bindings = intern.intern_struct_bindings(raw_struct_field_bindings);
        let struct_field_invalidations = intern.intern_string_keys(raw_struct_field_invalidations);
        let field_assignment_invalidations =
            intern.intern_string_keys(raw_field_assignment_invalidations);
        let local_binding_positions = intern.intern_string_keys(raw_local_binding_positions);
        let field_assignments = intern.intern_field_assignments(raw_field_assignments);
        Self {
            let_bindings,
            rstest_cases,
            case_param_names,
            table_bindings,
            module_constants,
            struct_field_bindings,
            struct_field_invalidations,
            field_assignments,
            local_binding_positions,
            field_assignment_invalidations,
            bare_std_path_imported: path_constructor_imports.path,
            bare_std_path_buf_imported: path_constructor_imports.path_buf,
        }
    }
    pub(crate) fn resolve_at_call(
        &self,
        arg: &str,
        call_line: usize,
        call_name: &str,
        call_text: &str,
    ) -> Vec<(String, ValueContext)> {
        self.resolve_at_position(arg, call_position(call_line, call_name, call_text))
    }

    pub(crate) fn field_assignment_value_unresolved_at_call(
        &self,
        arg: &str,
        call_line: usize,
        call_name: &str,
        call_text: &str,
    ) -> bool {
        let call_position = call_position(call_line, call_name, call_text);
        let arg = arg.trim().trim_end_matches([',', ';']);
        let arg = unwrap_shared_borrow(arg).unwrap_or(arg);
        let Some((object, field)) = field_projection(arg) else {
            return false;
        };
        let Some(assignment) = self.field_assignment_candidate_at(object, field, call_position)
        else {
            return false;
        };
        assignment.values.is_empty()
            || self.field_assignment_is_invalidated(object, assignment.position, call_position)
    }

    #[cfg(test)]
    pub(crate) fn resolve_at(&self, arg: &str, call_line: usize) -> Vec<(String, ValueContext)> {
        self.resolve_at_position(
            arg,
            SourcePosition {
                line: call_line,
                column: usize::MAX,
            },
        )
    }

    #[cfg(test)]
    pub(crate) fn resolve(&self, arg: &str) -> Vec<(String, ValueContext)> {
        let trimmed = arg.trim().trim_end_matches([',', ';']);
        self.resolve_expr_at_position(
            trimmed,
            SourcePosition {
                line: usize::MAX,
                column: usize::MAX,
            },
            true,
        )
    }

    fn resolve_at_position(
        &self,
        arg: &str,
        call_position: SourcePosition,
    ) -> Vec<(String, ValueContext)> {
        let trimmed = arg.trim().trim_end_matches([',', ';']);
        self.resolve_expr_at_position(trimmed, call_position, true)
    }

    fn resolve_expr_at_position(
        &self,
        trimmed: &str,
        call_position: SourcePosition,
        allow_shared_borrow: bool,
    ) -> Vec<(String, ValueContext)> {
        if trimmed.is_empty() {
            return Vec::new();
        }
        if allow_shared_borrow && let Some(inner) = unwrap_shared_borrow(trimmed) {
            return self.resolve_expr_at_position(inner, call_position, false);
        }
        if let Some(inner) = unwrap_option_or_result(trimmed) {
            return self.resolve_identifier_or_literal_at(inner.as_str(), call_position);
        }
        if let Some(inner) = unwrap_path_literal_constructor(trimmed, self) {
            return self.resolve_identifier_or_literal_at(inner.as_str(), call_position);
        }
        self.resolve_identifier_or_literal_at(trimmed, call_position)
    }

    fn resolve_identifier_or_literal_at(
        &self,
        expr: &str,
        call_position: SourcePosition,
    ) -> Vec<(String, ValueContext)> {
        if looks_like_literal(expr) {
            return vec![(expr.to_string(), ValueContext::FunctionArgument)];
        }
        if let Some((object, field)) = field_projection(expr)
            && let Some(assignment) =
                self.field_assignment_candidate_at(object, field, call_position)
        {
            if self.field_assignment_is_invalidated(object, assignment.position, call_position) {
                return Vec::new();
            }
            return assignment
                .values
                .iter()
                .map(|value| (value.as_ref().to_owned(), ValueContext::FunctionArgument))
                .collect();
        }
        if let Some((object, field)) = field_projection(expr)
            && let Some(binding) = self.struct_field_bindings.get(object)
            && binding.position.at_or_before(call_position)
            && !self
                .struct_field_invalidations
                .get(object)
                .is_some_and(|positions| {
                    positions
                        .iter()
                        .any(|position| position.at_or_before(call_position))
                })
            && let Some(value) = binding.fields.get(field)
        {
            return vec![(value.as_ref().to_owned(), ValueContext::FunctionArgument)];
        }
        if !is_simple_identifier(expr) {
            return Vec::new();
        }

        if let Some(value) = self.let_bindings.get(expr) {
            return vec![(value.as_ref().to_owned(), ValueContext::FunctionArgument)];
        }
        if let Some(idx) = self
            .case_param_names
            .iter()
            .position(|n| n.as_ref() == expr)
        {
            let mut out = Vec::new();
            for case in &self.rstest_cases {
                if let Some(value) = case.get(idx) {
                    out.push((value.as_ref().to_owned(), ValueContext::TableRow));
                }
            }
            if !out.is_empty() {
                return out;
            }
        }
        if let Some(values) = self.table_bindings.get(expr) {
            return values
                .iter()
                .map(|v| (v.as_ref().to_owned(), ValueContext::TableRow))
                .collect();
        }
        if let Some(value) = self.module_constants.get(expr) {
            return vec![(value.as_ref().to_owned(), ValueContext::FunctionArgument)];
        }
        Vec::new()
    }

    fn field_assignment_candidate_at(
        &self,
        object: &str,
        field: &str,
        call_position: SourcePosition,
    ) -> Option<&FieldAssignmentBinding> {
        let local_binding = self
            .local_binding_positions
            .get(object)?
            .iter()
            .copied()
            .filter(|position| position.at_or_before(call_position))
            .max_by_key(|position| (position.line, position.column))?;
        let assignment = self
            .field_assignments
            .get(object)?
            .get(field)?
            .iter()
            .filter(|assignment| {
                local_binding.at_or_before(assignment.position)
                    && assignment.position.at_or_before(call_position)
            })
            .max_by_key(|assignment| (assignment.position.line, assignment.position.column))?;
        Some(assignment)
    }

    fn field_assignment_is_invalidated(
        &self,
        object: &str,
        assignment_position: SourcePosition,
        call_position: SourcePosition,
    ) -> bool {
        self.field_assignment_invalidations
            .get(object)
            .is_some_and(|positions| {
                positions.iter().any(|position| {
                    assignment_position.at_or_before(*position)
                        && position.at_or_before(call_position)
                })
            })
    }
}

/// Per-test, per-seam resolution environment. The expensive
/// seam-independent scans live in [`ValueEnvFacts`]; each call-arg
/// lookup is a `BTreeMap` lookup plus a small list scan.
pub(crate) struct ValueEnv<'a> {
    seam: &'a RepoSeam,
    facts: &'a ValueEnvFacts,
}

impl<'a> ValueEnv<'a> {
    pub(crate) fn new(seam: &'a RepoSeam, facts: &'a ValueEnvFacts) -> Self {
        Self { seam, facts }
    }

    /// Resolve a single owner-call argument to one or more
    /// `(value, ValueContext)` records. Empty vec means "could not
    /// resolve" - caller leaves the arg as opaque (preserves the
    /// existing `activation_unknown` classification semantics).
    #[cfg(test)]
    pub(crate) fn resolve(&self, arg: &str) -> Vec<(String, ValueContext)> {
        self.facts.resolve(arg)
    }

    #[cfg(test)]
    pub(crate) fn resolve_at(&self, arg: &str, call_line: usize) -> Vec<(String, ValueContext)> {
        self.facts.resolve_at(arg, call_line)
    }

    pub(crate) fn resolve_at_call(
        &self,
        arg: &str,
        call_line: usize,
        call_name: &str,
        call_text: &str,
    ) -> Vec<(String, ValueContext)> {
        self.facts
            .resolve_at_call(arg, call_line, call_name, call_text)
    }

    pub(crate) fn field_assignment_value_unresolved_at_call(
        &self,
        arg: &str,
        call_line: usize,
        call_name: &str,
        call_text: &str,
    ) -> bool {
        self.facts
            .field_assignment_value_unresolved_at_call(arg, call_line, call_name, call_text)
    }

    /// Builder-method facts for the test body. The method name must
    /// align with one of the seam's interesting tokens
    /// (required-discriminator token, expected-sink token, or wrapped
    /// fixture override like `with_amount`) before the value counts.
    /// Without that guard, every `.with_seed(42)` would inflate
    /// observed values for unrelated seams.
    ///
    /// `test_body` is the raw body the facts were built from. The comment-free
    /// copy is rebuilt on each call rather than kept alive for every indexed
    /// test; every expected sink yields at least one allowed token, so the
    /// strip is not limited to seams that actually contain builder calls.
    pub(crate) fn builder_facts(&self, test_body: &str) -> Vec<ValueFact> {
        let allowed = self.allowed_builder_method_names();
        if allowed.is_empty() {
            return Vec::new();
        }
        // Every accepted method name contains an allowed token, and the strip
        // only drops comment tails and string contents (it keeps the quotes,
        // so it never joins separated text), so an identifier in the stripped
        // body is contiguous in the raw body. A body that names no allowed
        // token holds no matching call: skip the strip and the scan (#10932).
        if !allowed
            .iter()
            .any(|token| test_body.contains(token.as_str()))
        {
            return Vec::new();
        }
        let mut out = Vec::new();
        for cap in scan_builder_calls(&strip_comments_and_strings(test_body)) {
            if !builder_method_matches_allowed(&cap.method, &allowed) {
                continue;
            }
            for value in extract_inner_literals(&cap.arg) {
                out.push(ValueFact {
                    file: None,
                    line: cap.line,
                    text: format!(".{}({})", cap.method, cap.arg),
                    value,
                    context: ValueContext::BuilderMethod,
                });
            }
        }
        out
    }

    fn allowed_builder_method_names(&self) -> std::collections::BTreeSet<String> {
        use std::collections::BTreeSet;
        let mut allowed: BTreeSet<String> = BTreeSet::new();
        // Required-discriminator tokens.
        let rd_text = match self.seam.required_discriminator() {
            RequiredDiscriminator::BoundaryValue { description }
            | RequiredDiscriminator::ReturnValue { description } => description.as_str(),
            RequiredDiscriminator::ErrorVariant { variant } => variant.as_str(),
            RequiredDiscriminator::FieldValue { field } => field.as_str(),
            RequiredDiscriminator::Effect { sink } => sink.as_str(),
            RequiredDiscriminator::MatchArmTaken { arm } => arm.as_str(),
            RequiredDiscriminator::CallSite { target } => target.as_str(),
        };
        for token in identifier_tokens(rd_text) {
            allowed.insert(token);
        }
        // Expected-sink tag (e.g., `return_value`, `error_channel`).
        for token in identifier_tokens(self.seam.expected_sink().as_str()) {
            allowed.insert(token);
        }
        allowed
    }
}

/// Look up the test's home-file facts in the index. The test fact
/// stores the original file path; we use it to find the matching
/// FileFacts entry.
fn file_facts_for<'a>(test: &TestSummary, index: &'a RustIndex) -> Option<FileFactsView<'a>> {
    index.files().get(&test.file)
}

#[derive(Clone, Copy, Default)]
struct PathConstructorImports {
    path: bool,
    path_buf: bool,
}

/// Same-file syntactic import/shadow scan for bare path
/// constructors. This intentionally does not resolve modules; it only
/// lets `Path::new(...)` / `PathBuf::from(...)` count when the file
/// text imports `std::path::Path` / `std::path::PathBuf` by that
/// exact bare name and does not define a same-file item with that
/// name.
fn extract_path_constructor_imports(file_source: &str) -> PathConstructorImports {
    let cleaned = strip_comments_and_strings(file_source);
    let mut imports = PathConstructorImports::default();
    for line in cleaned.lines() {
        let trimmed = line.trim();
        let Some(import) = trimmed.strip_prefix("use ") else {
            continue;
        };
        collect_std_path_constructor_imports(import.trim(), &mut imports);
    }
    let shadows = path_constructor_shadows(&cleaned);
    PathConstructorImports {
        path: imports.path && !shadows.path,
        path_buf: imports.path_buf && !shadows.path_buf,
    }
}

fn collect_std_path_constructor_imports(import: &str, imports: &mut PathConstructorImports) {
    let import = import.trim_end_matches(';').trim();
    match import {
        "std::path::Path" | "::std::path::Path" => {
            imports.path = true;
            return;
        }
        "std::path::PathBuf" | "::std::path::PathBuf" => {
            imports.path_buf = true;
            return;
        }
        _ => {}
    }

    let Some(rest) = import
        .strip_prefix("std::path::{")
        .or_else(|| import.strip_prefix("::std::path::{"))
    else {
        return;
    };
    let Some(body) = rest.strip_suffix('}') else {
        return;
    };
    for item in body.split(',').map(str::trim) {
        match item {
            "Path" => imports.path = true,
            "PathBuf" => imports.path_buf = true,
            _ => {}
        }
    }
}

fn path_constructor_shadows(cleaned_source: &str) -> PathConstructorImports {
    let mut shadows = PathConstructorImports::default();
    for line in cleaned_source.lines() {
        let trimmed = line.trim();
        if item_defines_name(trimmed, "Path") {
            shadows.path = true;
        }
        if item_defines_name(trimmed, "PathBuf") {
            shadows.path_buf = true;
        }
    }
    shadows
}

fn item_defines_name(line: &str, name: &str) -> bool {
    let line = strip_visibility_prefix(line);
    for prefix in ["struct ", "enum ", "type ", "trait ", "mod ", "union "] {
        if let Some(rest) = line.strip_prefix(prefix) {
            let ident = rest
                .split(|ch: char| !crate::analysis::is_name_letter(ch) && ch != '_')
                .next()
                .unwrap_or_default();
            if ident == name {
                return true;
            }
        }
    }
    false
}

/// Drop leading `#[...]` attribute groups written on the same line as an
/// item (`#[cfg(test)] const LIMIT: u32 = 5;`), so the item keyword is seen.
fn strip_leading_attributes(mut line: &str) -> &str {
    while let Some(rest) = line.strip_prefix("#[") {
        let mut depth = 1usize;
        let mut end = None;
        for (i, ch) in rest.char_indices() {
            match ch {
                '[' => depth += 1,
                ']' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(i);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(end) = end else {
            return line;
        };
        line = rest[end + 1..].trim_start();
    }
    line
}

fn strip_visibility_prefix(line: &str) -> &str {
    let Some(rest) = line.strip_prefix("pub") else {
        return line;
    };
    let rest = rest.trim_start();
    if let Some(rest) = rest.strip_prefix('(')
        && let Some((_, after_visibility)) = rest.split_once(')')
    {
        return after_visibility.trim_start();
    }
    rest
}

/// `let IDENT = LITERAL;` and `let IDENT: T = LITERAL;` scan. Walks
/// every `let ` token in the cleaned body (comments and string
/// contents already stripped) and parses the binding statement up to
/// the next top-level `;`. Handles multi-statement-per-line bodies
/// (`fn t() { let a = 1; let b = 2; ... }`). Non-literal RHS yields
/// no binding (stays syntactic).
fn extract_let_bindings(body: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let cleaned = strip_comments_and_strings(body);
    for start in find_all(&cleaned, "let ") {
        let after_let = &cleaned[start + 4..];
        // Find the end of this binding statement: the next top-level
        // `;` (depth 0 of paren/bracket/brace).
        let stmt_end = top_level_semicolon(after_let).unwrap_or(after_let.len());
        let stmt = &after_let[..stmt_end];
        // Split into LHS / RHS at the first top-level `=` (avoiding
        // `==` and similar).
        let Some(eq_idx) = first_single_eq(stmt) else {
            continue;
        };
        let (lhs, rhs) = stmt.split_at(eq_idx);
        let rhs = rhs[1..].trim();
        // LHS may have type ascription `IDENT: T`. Take everything
        // before the first `:`.
        let ident_part = lhs.split(':').next().unwrap_or(lhs).trim();
        // Strip optional `mut` keyword.
        let ident = ident_part.strip_prefix("mut ").unwrap_or(ident_part).trim();
        if !is_simple_identifier(ident) {
            continue;
        }
        if !looks_like_literal(rhs) {
            continue;
        }
        out.insert(ident.to_string(), rhs.to_string());
    }
    out
}

fn extract_owner_call_let_bindings(body: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let cleaned = strip_comments_and_strings(body);
    for start in find_all(&cleaned, "let ") {
        let after_let = &cleaned[start + 4..];
        let stmt_end = top_level_semicolon(after_let).unwrap_or(after_let.len());
        let stmt = &after_let[..stmt_end];
        let Some(eq_idx) = first_single_eq(stmt) else {
            continue;
        };
        let (lhs, rhs) = stmt.split_at(eq_idx);
        let rhs = rhs[1..].trim();
        let ident_part = lhs.split(':').next().unwrap_or(lhs).trim();
        let ident = ident_part.strip_prefix("mut ").unwrap_or(ident_part).trim();
        if !is_simple_identifier(ident) {
            continue;
        }
        if !admitted_let_binding_rhs(rhs) {
            continue;
        }
        out.insert(ident.to_string(), rhs.to_string());
    }
    out
}

/// The literal a test body binds to `ident` through `let IDENT = LITERAL;`
/// (the same scan [`ValueEnvFacts`] uses), for consumers that resolve one
/// owner-call argument without a repo seam (the check-path activation
/// stage). That consumer can promote a finding to `exposed`, so it fails
/// closed where the seam scan is permissive: `None` when the identifier
/// has no literal `let` binding, is declared `mut`, or is declared by more
/// than one `let` in the body (a shadow may rebind it to a computed value).
pub(crate) fn test_let_bound_literal(body: &str, ident: &str) -> Option<String> {
    if !test_has_one_immutable_let_before(body, ident, body.len()) {
        return None;
    }
    extract_owner_call_let_bindings(body)
        .remove(ident)
        .map(let_binding_owner_input_spelling)
}

/// Spelling of a single-binding `let` initializer when read as an owner-call
/// input. Typed decimal suffixes (`7u64`) and radix spellings (`0xff`,
/// `0xff_u64`) keep source text; plain decimals normalize for value compare
/// (#21878, #18005).
fn let_binding_owner_input_spelling(value: String) -> String {
    if integer_literal_has_radix_prefix(&value) {
        return value;
    }
    if parse_rust_integer_literal_for_let_binding(&value).is_some()
        && value.chars().any(|ch| ch.is_ascii_alphabetic())
    {
        return value;
    }
    parse_rust_integer_literal_for_let_binding(&value)
        .map(|parsed| parsed.to_string())
        .unwrap_or(value)
}

/// The initializer of the one immutable `let IDENT = ..;` a test body binds
/// `ident` with, under the same single-binding rule as
/// [`test_let_bound_literal`]. `None` when the statement carries an attribute
/// (a `cfg` may drop it) or no initializer.
pub(crate) fn test_let_initializer(body: &str, ident: &str) -> Option<String> {
    use ra_ap_syntax::ast::{HasAttrs, HasName};
    use ra_ap_syntax::{AstNode, ast};
    if !test_has_one_immutable_let_before(body, ident, body.len()) {
        return None;
    }
    let parse = crate::analysis::syntax::parse_clean_source_file(body)?;
    let mut bound = parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::LetStmt::cast)
        .filter(|statement| {
            matches!(statement.pat(), Some(ast::Pat::IdentPat(pattern))
                if pattern.name().is_some_and(|name| name.text() == ident))
        });
    let statement = bound.next()?;
    if bound.next().is_some()
        || statement.attrs().next().is_some()
        || statement.let_else().is_some()
    {
        return None;
    }
    Some(statement.initializer()?.syntax().text().to_string())
}

/// Start offsets of a `let` keyword followed by whitespace in masked source.
pub(crate) fn let_keyword_offsets(source: &str) -> impl Iterator<Item = usize> + '_ {
    source.match_indices("let").filter_map(|(at, keyword)| {
        let before = source[..at].chars().next_back();
        let rest = &source[at + keyword.len()..];
        (!before.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
            && rest.starts_with(char::is_whitespace))
        .then_some(at)
    })
}

/// Whether the only possible binding at `at` is a plain immutable `let`.
pub(crate) fn test_has_one_immutable_let_before(body: &str, ident: &str, at: usize) -> bool {
    let Some(prefix) = body.get(..at) else {
        return false;
    };
    let cleaned = strip_comments_and_strings(prefix);
    let mut declarations = let_keyword_offsets(&cleaned).filter_map(|start| {
        let after_let = &cleaned[start + "let".len()..];
        let stmt = &after_let[..top_level_semicolon(after_let).unwrap_or(after_let.len())];
        let lhs = &stmt[..first_single_eq(stmt).unwrap_or(stmt.len())];
        let_binding_ident(lhs).filter(|(name, _)| *name == ident)
    });
    if !matches!(declarations.next(), Some((_, false))) || declarations.next().is_some() {
        return false;
    }
    // A tuple or struct `let` pattern, a `for`, `if let`, closure or match
    // binding of the same name is a second binding the simple-`let` scan above
    // cannot see: `let n = 10; let (n, _) = (9, 1); owner(n)` calls with 9.
    // The parser counts every pattern; the lexical scan covers macro bodies.
    let (source, at) =
        if body.trim_start().starts_with("fn ") || body.trim_start().starts_with("#[") {
            (body.to_string(), at)
        } else {
            let wrapper = "fn __test() {\n";
            (format!("{wrapper}{body}\n}}"), wrapper.len() + at)
        };
    // `match_arm_pattern` is not used: it reads a one-line `match n { .. }`
    // scrutinee as an arm pattern, and the parser already counts real arms.
    let lexical_rebind = cleaned.lines().any(|line| {
        for_patterns(line)
            .chain(let_patterns(line, "if let "))
            .chain(let_patterns(line, "while let "))
            .chain(closure_param_patterns(line))
            .any(|pattern| contains_identifier_token(pattern, ident))
    });
    crate::analysis::syntax::fn_name_binding_count_before(&source, ident, at) == Some(1)
        && !non_simple_let_positions(&cleaned, 0).contains_key(ident)
        && !lexical_rebind
        && !inner_block_imports(&source, ident)
}

/// Whether a `use` in a block inside the function may bring in another item
/// called `ident`, which hides an outer `let` there:
/// `let n = 2; { use limits::n; owner(n) }` (#20375). Only a block that also
/// mentions the name matters. A `use` in the function's own block cannot hide
/// it: a `let` hides the items of its own block.
fn inner_block_imports(source: &str, ident: &str) -> bool {
    use ra_ap_syntax::ast::HasName;
    use ra_ap_syntax::{AstNode, ast};
    if !source.contains("use") {
        return false;
    }
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return true;
    };
    parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Use::cast)
        .filter(|item| {
            let mut blocks = item.syntax().ancestors().filter_map(ast::BlockExpr::cast);
            let Some(block) = blocks.next() else {
                return false;
            };
            blocks.next().is_some()
                && block
                    .syntax()
                    .descendants_with_tokens()
                    .filter_map(|element| element.into_token())
                    .filter(|token| {
                        !token
                            .parent_ancestors()
                            .any(|node| ast::Use::can_cast(node.kind()))
                    })
                    .any(|token| {
                        token.text().trim_start_matches("r#") == ident.trim_start_matches("r#")
                    })
        })
        .flat_map(|item| item.syntax().descendants().filter_map(ast::UseTree::cast))
        .filter(|tree| tree.use_tree_list().is_none())
        .any(|tree| {
            let last_segment = |tree: ast::UseTree| tree.path()?.segment();
            let name = match tree.rename() {
                Some(rename) => rename.name().map(|name| name.text().to_string()),
                // `limits::{self}` brings in `limits`, `limits::{Other}` does not.
                None => tree
                    .syntax()
                    .ancestors()
                    .filter_map(ast::UseTree::cast)
                    .filter_map(last_segment)
                    .find(|segment| segment.self_token().is_none())
                    .and_then(|segment| segment.name_ref())
                    .map(|name| name.text().to_string()),
            };
            tree.star_token().is_some()
                || name.is_some_and(|name| {
                    name.trim_start_matches("r#") == ident.trim_start_matches("r#")
                })
        })
}

/// What one source file says about a named constant, for consumers that
/// compare a changed boundary against a `const` operand
/// (`amount >= DISCOUNT_THRESHOLD`). Reuses the same-file declaration scan
/// behind [`ValueEnvFacts`]'s module constants, and fails closed where that
/// scan is permissive: a name declared more than once in the file (for
/// example in two inline modules) is ambiguous, and only an integer literal
/// counts as a visible value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NamedConstant {
    /// Declared exactly once as `[pub[(..)]] const NAME: T = <integer>;`.
    Value(String),
    /// Declared exactly once, but its value is not a plain integer literal
    /// (a computed initializer, a typed suffix, a string, or a `static mut`).
    Opaque,
    /// Declared more than once in the file.
    Ambiguous,
    /// Not declared in the file.
    Undeclared,
    /// Declared exactly once in the file, but not where the owner sees it
    /// (#20577): in another module, another function's body or an `impl`.
    OtherModule,
}

/// Look up `name` among the file's `const`/`static` declarations.
pub(crate) fn named_constant(file_source: &str, name: &str) -> NamedConstant {
    if !is_simple_identifier(name) {
        return NamedConstant::Undeclared;
    }
    let cleaned = strip_comments_and_strings(file_source);
    let mut declarations = 0usize;
    let mut mutable = false;
    for line in cleaned.lines() {
        let item = strip_visibility_prefix(strip_leading_attributes(line.trim()));
        let (rest, is_mut) = if let Some(rest) = item.strip_prefix("const ") {
            (rest, false)
        } else if let Some(rest) = item.strip_prefix("static mut ") {
            (rest, true)
        } else if let Some(rest) = item.strip_prefix("static ") {
            (rest, false)
        } else {
            continue;
        };
        let declared = rest.split([':', '=']).next().unwrap_or(rest).trim();
        if declared == name {
            declarations += 1;
            mutable |= is_mut;
        }
    }
    match declarations {
        0 => NamedConstant::Undeclared,
        1 if !mutable => extract_module_constants(file_source)
            .remove(name)
            .filter(|value| is_integer_literal(value))
            .map_or(NamedConstant::Opaque, NamedConstant::Value),
        1 => NamedConstant::Opaque,
        _ => NamedConstant::Ambiguous,
    }
}

impl NamedConstant {
    /// The constant's visible integer value.
    pub(crate) fn value(&self) -> Option<&str> {
        match self {
            NamedConstant::Value(value) => Some(value),
            _ => None,
        }
    }

    /// A test argument that names the constant is the boundary value by
    /// identity only when the file declares that constant exactly once.
    pub(crate) fn is_declared_once(&self) -> bool {
        matches!(self, NamedConstant::Value(_) | NamedConstant::Opaque)
    }

    /// Why the value is not statically visible, for honest evidence text.
    pub(crate) fn limitation(&self) -> &'static str {
        match self {
            NamedConstant::Value(_) => "its literal value is visible",
            NamedConstant::Opaque => "its initializer is not a plain integer literal",
            NamedConstant::Ambiguous => "the owner's file declares it more than once",
            NamedConstant::Undeclared => "it is not declared in the owner's file",
            NamedConstant::OtherModule => {
                "the owner's file declares it, but the analysis cannot show that the owner reads that declaration"
            }
        }
    }
}

/// True when a test outside the owner's file may name its own constant
/// rather than the owner's: its file declares the same name, or its source
/// is not available to check. A test in the owner's own file needs no check
/// here, because a second declaration there already makes the owner lookup
/// [`NamedConstant::Ambiguous`].
pub(crate) fn test_file_may_shadow_constant(
    owner_file: &std::path::Path,
    test_file: &std::path::Path,
    test_file_source: Option<&str>,
    name: &str,
) -> bool {
    test_file != owner_file
        && test_file_source
            .is_none_or(|source| named_constant(source, name) != NamedConstant::Undeclared)
}

/// The constant a comparison operand names, when the operand is
/// constant-shaped: an upper-case identifier (`DISCOUNT_THRESHOLD`),
/// optionally `Self::` qualified. Anything else is not a named constant.
pub(crate) fn constant_operand_name(operand: &str) -> Option<&str> {
    let operand = operand.trim();
    let name = operand.strip_prefix("Self::").unwrap_or(operand);
    (name.starts_with(|ch: char| ch.is_ascii_uppercase())
        && name
            .chars()
            .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_'))
    .then_some(name)
}

/// A boundary operand that offsets a constant by an integer literal
/// (`CURRENT - 2`, `LIMIT + 1`, `Self::MAX - 1`): the constant's name and
/// the signed offset. Anything else (two constants, a suffixed or
/// non-integer literal, a nested expression) is `None` (#6671).
pub(crate) fn constant_offset_operand(operand: &str) -> Option<(&str, i128)> {
    let operand = operand.trim();
    let split = operand.find(['+', '-'])?;
    let (name, rest) = operand.split_at(split);
    let sign = if rest.starts_with('-') { -1 } else { 1 };
    let literal = rest.get(1..)?.trim();
    if literal.is_empty()
        || !literal.starts_with(|ch: char| ch.is_ascii_digit())
        || !literal.chars().all(|ch| ch.is_ascii_digit() || ch == '_')
    {
        return None;
    }
    let magnitude = literal.replace('_', "").parse::<i128>().ok()?;
    let name = constant_operand_name(name.trim())?;
    Some((name, sign * magnitude))
}

/// A plain decimal constant value (`NamedConstant::Value`) plus a signed
/// offset, rendered in decimal; `None` when the value is not a plain
/// decimal integer or the sum overflows (#6671).
pub(crate) fn offset_integer_value(declared: &str, offset: i128) -> Option<String> {
    if !is_integer_literal(declared.trim()) {
        return None;
    }
    parse_integer_literal(declared)?
        .checked_add(offset)
        .map(|value| value.to_string())
}

/// True when one call argument names the constant `name` itself, bare or
/// through a plain path (`DISCOUNT_THRESHOLD`, `&DISCOUNT_THRESHOLD`,
/// `pricing::DISCOUNT_THRESHOLD`).
pub(crate) fn argument_names_constant(argument: &str, name: &str) -> bool {
    let argument = argument.trim().trim_start_matches('&').trim();
    if argument == name {
        return true;
    }
    argument
        .strip_suffix(name)
        .and_then(|path| path.strip_suffix("::"))
        .is_some_and(|path| !path.is_empty() && path.split("::").all(is_simple_identifier))
}

const RUST_INTEGER_SUFFIXES: [&str; 12] = [
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
];

/// Whether `text` spells one Rust integer literal (decimal, radix-prefixed,
/// optional `_` separators, optional type suffix, optional unary `-`).
pub(crate) fn is_rust_integer_literal(text: &str) -> bool {
    parse_rust_integer_literal_for_let_binding(text).is_some()
}

/// Whether `text` spells a radix-prefixed Rust integer (`0x`, `0b`, `0o`).
pub(crate) fn integer_literal_has_radix_prefix(text: &str) -> bool {
    let body = text.trim().strip_prefix('-').unwrap_or(text.trim()).trim();
    let bytes = body.as_bytes();
    bytes.first() == Some(&b'0')
        && bytes.len() > 1
        && matches!(bytes.get(1), Some(b'x' | b'X' | b'b' | b'B' | b'o' | b'O'))
}

/// The `i128` value of a plain Rust integer literal. Computed expressions,
/// floats, strings and identifiers are not literals.
pub(crate) fn parse_rust_integer_literal(text: &str) -> Option<i128> {
    parse_rust_integer_literal_with_suffix_policy(text, SuffixStripPolicy::Conservative)
}

pub(crate) fn parse_rust_integer_literal_for_let_binding(text: &str) -> Option<i128> {
    parse_rust_integer_literal_with_suffix_policy(text, SuffixStripPolicy::TypedSuffix)
}

#[derive(Copy, Clone, Eq, PartialEq)]
enum SuffixStripPolicy {
    Conservative,
    TypedSuffix,
}

fn parse_rust_integer_literal_with_suffix_policy(
    text: &str,
    suffix_policy: SuffixStripPolicy,
) -> Option<i128> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let negative = trimmed.starts_with('-');
    let body = trimmed.strip_prefix('-').unwrap_or(trimmed).trim();
    let body = strip_rust_integer_suffix(body, suffix_policy)?;
    let magnitude = parse_rust_integer_body(body)?;
    if negative {
        magnitude.checked_neg()
    } else {
        Some(magnitude)
    }
}

/// Magnitude of a suffix-free integer literal spelling (no leading `-`).
fn parse_rust_integer_body(body: &str) -> Option<i128> {
    let first = body.chars().next()?;
    if !first.is_ascii_digit() {
        return None;
    }
    let bytes = body.as_bytes();
    if bytes.first() == Some(&b'0') && body.len() > 1 {
        match bytes.get(1).copied() {
            Some(b'x' | b'X') => radix_literal_magnitude(&body[2..], 16),
            Some(b'b' | b'B') => radix_literal_magnitude(&body[2..], 2),
            Some(b'o' | b'O') => radix_literal_magnitude(&body[2..], 8),
            Some(b'_') => None,
            _ => decimal_literal_magnitude(body),
        }
    } else {
        decimal_literal_magnitude(body)
    }
}

fn decimal_literal_magnitude(body: &str) -> Option<i128> {
    if !body.chars().all(|ch| ch.is_ascii_digit() || ch == '_') {
        return None;
    }
    let digits: String = body.chars().filter(|ch| ch.is_ascii_digit()).collect();
    (!digits.is_empty()).then(|| digits.parse::<i128>().ok())?
}

fn radix_literal_magnitude(digits: &str, radix: u32) -> Option<i128> {
    if !radix_digit_run(digits, radix) {
        return None;
    }
    let compact: String = digits.chars().filter(|ch| *ch != '_').collect();
    i128::from_str_radix(&compact, radix).ok()
}

fn radix_digit_run(text: &str, radix: u32) -> bool {
    let mut saw_digit = false;
    for ch in text.chars() {
        if ch == '_' {
            continue;
        }
        match ch.to_digit(radix) {
            Some(_) => saw_digit = true,
            None => return false,
        }
    }
    saw_digit
}

/// Two integer literal spellings name the same value when they are equal
/// text or parse to the same `i128` (for example `255` and `0xff`).
pub(crate) fn integer_literals_equal(left: &str, right: &str) -> bool {
    if left.trim() == right.trim() {
        return true;
    }
    fn parse_for_value_compare(text: &str) -> Option<i128> {
        parse_rust_integer_literal(text)
            .or_else(|| parse_rust_integer_literal_for_let_binding(text))
    }
    match (
        parse_for_value_compare(left),
        parse_for_value_compare(right),
    ) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

fn strip_rust_integer_suffix(body: &str, policy: SuffixStripPolicy) -> Option<&str> {
    for suffix in RUST_INTEGER_SUFFIXES {
        if let Some(prefix) = body.strip_suffix(suffix) {
            let strip = match policy {
                SuffixStripPolicy::Conservative => prefix.is_empty() || prefix.ends_with('_'),
                SuffixStripPolicy::TypedSuffix => !prefix.is_empty(),
            };
            if strip {
                return Some(prefix.trim_end_matches('_'));
            }
        }
    }
    Some(body)
}

/// Plain decimal spellings only (`10`, `_255`). Suffixed, hex, octal and
/// binary initializers stay opaque for same-file `const` visibility
/// (#6671, `NamedConstant::Opaque`).
fn is_integer_literal(value: &str) -> bool {
    is_plain_decimal_integer_literal(value)
}

fn is_plain_decimal_integer_literal(value: &str) -> bool {
    let body = value
        .trim()
        .strip_prefix('-')
        .unwrap_or(value.trim())
        .trim();
    if strip_rust_integer_suffix(body, SuffixStripPolicy::Conservative) != Some(body) {
        return false;
    }
    let bytes = body.as_bytes();
    if bytes.first() == Some(&b'0')
        && body.len() > 1
        && matches!(
            bytes.get(1),
            Some(b'x' | b'X' | b'b' | b'B' | b'o' | b'O' | b'_')
        )
    {
        return false;
    }
    decimal_literal_magnitude(body).is_some()
}

/// Position of the first top-level `;` in `text`, or `None` if no
/// such terminator exists. Top-level = depth 0 of `()`/`[]`/`{}`.
pub(super) fn top_level_semicolon(text: &str) -> Option<usize> {
    let mut depth: i32 = 0;
    for (i, b) in text.bytes().enumerate() {
        match b {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b';' if depth == 0 => return Some(i),
            _ => {}
        }
    }
    None
}

/// Position of the first top-level `=` that is NOT part of `==`,
/// `!=`, `<=`, `>=`. Used to split `IDENT[: T] = RHS` cleanly.
fn first_single_eq(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth: i32 = 0;
    for i in 0..bytes.len() {
        match bytes[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'=' if depth == 0 => {
                let next = bytes.get(i + 1).copied();
                let prev = if i > 0 { Some(bytes[i - 1]) } else { None };
                if next == Some(b'=') {
                    continue;
                }
                if matches!(prev, Some(b'!') | Some(b'<') | Some(b'>')) {
                    continue;
                }
                return Some(i);
            }
            _ => {}
        }
    }
    None
}

/// Find `const NAME: T = LITERAL;` and `static NAME: T = LITERAL;`
/// at the file's top level. Naive line scan; stays inside the
/// "same source file" scope.
fn extract_module_constants(file_source: &str) -> BTreeMap<String, String> {
    let cleaned = strip_comments_and_strings(file_source);
    let mut out = BTreeMap::new();
    for line in cleaned.lines() {
        let trimmed = line.trim();
        let rest = trimmed
            .strip_prefix("pub const ")
            .or_else(|| trimmed.strip_prefix("const "))
            .or_else(|| trimmed.strip_prefix("pub static "))
            .or_else(|| trimmed.strip_prefix("static "))
            .or_else(|| trimmed.strip_prefix("pub(crate) const "))
            .or_else(|| trimmed.strip_prefix("pub(crate) static "));
        let Some(rest) = rest else { continue };
        let rest = rest.trim_end_matches(';').trim();
        let Some(eq_idx) = rest.find('=') else {
            continue;
        };
        if rest.as_bytes().get(eq_idx + 1) == Some(&b'=') {
            continue;
        }
        let (lhs, rhs) = rest.split_at(eq_idx);
        let rhs = rhs[1..].trim();
        let ident = lhs.split(':').next().unwrap_or(lhs).trim();
        let ident = ident.strip_prefix("mut ").unwrap_or(ident);
        if !is_simple_identifier(ident) {
            continue;
        }
        if !looks_like_literal(rhs) {
            continue;
        }
        out.insert(ident.to_string(), rhs.to_string());
    }
    out
}

fn extract_struct_field_bindings(
    body: &str,
    start_line: usize,
    invalid_idents: &[String],
) -> (
    BTreeMap<String, StructFieldBinding>,
    BTreeMap<String, Vec<SourcePosition>>,
) {
    let mut out = BTreeMap::new();
    let mut invalidations: BTreeMap<String, Vec<SourcePosition>> = invalid_idents
        .iter()
        .map(|ident| {
            (
                ident.clone(),
                vec![SourcePosition {
                    line: start_line,
                    column: 0,
                }],
            )
        })
        .collect();
    let cleaned = strip_comments_and_strings(body);
    let mut locations = OffsetPositions::new(&cleaned, start_line);
    for start in find_all(&cleaned, "let ") {
        let position = locations.at(start);
        let after_let = &cleaned[start + 4..];
        let stmt_end = top_level_semicolon(after_let).unwrap_or(after_let.len());
        let stmt = &after_let[..stmt_end];
        let Some(eq_idx) = first_single_eq(stmt) else {
            continue;
        };
        let (lhs, rhs) = stmt.split_at(eq_idx);
        let rhs = rhs[1..].trim();
        let Some((ident, is_mut)) = let_binding_ident(lhs) else {
            continue;
        };
        if out.contains_key(ident) {
            push_invalidation(&mut invalidations, ident, position);
            continue;
        }
        if is_mut {
            push_invalidation(&mut invalidations, ident, position);
            continue;
        }
        let fields = extract_struct_literal_fields(rhs);
        if !fields.is_empty() {
            out.insert(
                ident.to_string(),
                StructFieldBinding {
                    position,
                    fields: fields
                        .into_iter()
                        .map(|(name, value)| (Arc::<str>::from(name), Arc::<str>::from(value)))
                        .collect(),
                },
            );
        } else {
            push_invalidation(&mut invalidations, ident, position);
        }
    }
    if out.is_empty() {
        return (out, invalidations);
    }
    let shadowing = ShadowingPositions::scan(&cleaned, start_line);
    let field_writes = field_write_positions(&cleaned, start_line);
    for ident in out.keys() {
        let positions = shadowing
            .non_simple_lets(ident)
            .iter()
            .chain(positions_for(&field_writes, ident))
            .chain(shadowing.non_lets(ident));
        for position in positions {
            push_invalidation(&mut invalidations, ident, *position);
        }
    }
    (out, invalidations)
}

fn extract_local_binding_positions(
    body: &str,
    start_line: usize,
) -> BTreeMap<String, Vec<SourcePosition>> {
    let mut bindings: BTreeMap<String, Vec<SourcePosition>> = BTreeMap::new();
    let mut locations = OffsetPositions::new(body, start_line);
    for start in find_all(body, "let ") {
        let after_let = &body[start + 4..];
        let stmt_end = top_level_semicolon(after_let).unwrap_or(after_let.len());
        let stmt = &after_let[..stmt_end];
        let Some(eq_idx) = first_single_eq(stmt) else {
            continue;
        };
        let (lhs, _) = stmt.split_at(eq_idx);
        let Some((ident, _is_mut)) = let_binding_ident(lhs) else {
            continue;
        };
        bindings
            .entry(ident.to_string())
            .or_default()
            .push(locations.at(start));
    }
    bindings
}

fn extract_field_assignments(
    body: &str,
    start_line: usize,
    module_constants: &BTreeMap<Arc<str>, Arc<str>>,
) -> BTreeMap<(String, String), Vec<FieldAssignmentBinding>> {
    let mut assignments: BTreeMap<(String, String), Vec<FieldAssignmentBinding>> = BTreeMap::new();
    let mut locations = OffsetPositions::new(body, start_line);
    let mut line_offset = 0;
    for line in body.lines() {
        let mut segment_offset = 0;
        for segment in line.split(';') {
            let leading = segment.len().saturating_sub(segment.trim_start().len());
            let statement = segment.trim().trim_start_matches('{').trim();
            let Some(eq_idx) = first_single_eq(statement) else {
                segment_offset += segment.len() + 1;
                continue;
            };
            let (lhs, rhs) = statement.split_at(eq_idx);
            let Some((object, field)) = field_projection(lhs.trim()) else {
                segment_offset += segment.len() + 1;
                continue;
            };
            let rhs = rhs[1..].trim();
            let assignment_offset = line_offset + segment_offset + leading;
            let values = if is_unconditional_test_statement(body, assignment_offset) {
                resolve_field_assignment_values(rhs, module_constants)
            } else {
                Vec::new()
            };
            assignments
                .entry((object.to_string(), field.to_string()))
                .or_default()
                .push(FieldAssignmentBinding {
                    position: locations.at(assignment_offset),
                    values: values.into_iter().map(Arc::<str>::from).collect(),
                });
            segment_offset += segment.len() + 1;
        }
        line_offset += line.len() + 1;
    }
    assignments
}

fn resolve_field_assignment_values(
    rhs: &str,
    module_constants: &BTreeMap<Arc<str>, Arc<str>>,
) -> Vec<String> {
    let rhs = rhs.trim();
    if looks_like_literal(rhs) {
        return vec![rhs.to_string()];
    }
    if module_constants.contains_key(rhs) {
        return vec![rhs.to_string()];
    }
    let Some((constant, operator, offset)) = split_constant_offset(rhs) else {
        return Vec::new();
    };
    let Some(base) = module_constants
        .get(constant)
        .and_then(|value| parse_integer_literal(value))
    else {
        return Vec::new();
    };
    let Some(offset) = parse_integer_literal(offset) else {
        return Vec::new();
    };
    let value = match operator {
        '+' => base.checked_add(offset),
        '-' => base.checked_sub(offset),
        _ => None,
    };
    value
        .map(|value| vec![value.to_string()])
        .unwrap_or_default()
}

fn split_constant_offset(rhs: &str) -> Option<(&str, char, &str)> {
    for operator in ['+', '-'] {
        let Some(index) = rhs
            .char_indices()
            .find_map(|(index, ch)| (ch == operator && index > 0).then_some(index))
        else {
            continue;
        };
        let (constant, offset) = rhs.split_at(index);
        let constant = constant.trim();
        let offset = offset[operator.len_utf8()..].trim();
        if is_simple_identifier(constant) && !offset.is_empty() {
            return Some((constant, operator, offset));
        }
    }
    None
}

fn parse_integer_literal(value: &str) -> Option<i128> {
    let normalized: String = value.trim().chars().filter(|ch| *ch != '_').collect();
    normalized.parse::<i128>().ok()
}

/// Whether a `let` RHS may be indexed for owner-call activation (#21878).
/// Broader than [`looks_like_literal`] so radix and typed-suffix integers keep
/// source spelling without widening [`ValueEnvFacts`] literal admission.
fn admitted_let_binding_rhs(rhs: &str) -> bool {
    looks_like_literal(rhs) || is_rust_integer_literal(rhs)
}

fn is_unconditional_test_statement(body: &str, offset: usize) -> bool {
    let mut depth = 0usize;
    for ch in body[..offset.min(body.len())].chars() {
        match ch {
            '{' => depth = depth.saturating_add(1),
            '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    depth == 1
}

fn field_assignment_invalidations(
    body: &str,
    start_line: usize,
    invalid_idents: &[String],
    local_bindings: &BTreeMap<String, Vec<SourcePosition>>,
) -> BTreeMap<String, Vec<SourcePosition>> {
    let mutable_borrows = mutable_borrow_positions(body, start_line);
    let mut invalidations: BTreeMap<String, Vec<SourcePosition>> = invalid_idents
        .iter()
        .map(|ident| {
            (
                ident.clone(),
                vec![SourcePosition {
                    line: start_line,
                    column: 0,
                }],
            )
        })
        .collect();
    if local_bindings.is_empty() {
        return invalidations;
    }
    let shadowing = ShadowingPositions::scan(body, start_line);
    for ident in local_bindings.keys() {
        let positions = shadowing
            .non_simple_lets(ident)
            .iter()
            .chain(shadowing.non_lets(ident))
            .chain(mutable_borrows.get(ident).into_iter().flatten());
        for position in positions {
            push_invalidation(&mut invalidations, ident, *position);
        }
    }
    invalidations
}

fn mutable_borrow_positions(
    body: &str,
    start_line: usize,
) -> BTreeMap<String, Vec<SourcePosition>> {
    let bytes = body.as_bytes();
    let mut positions: BTreeMap<String, Vec<SourcePosition>> = BTreeMap::new();
    let mut locations = OffsetPositions::new(body, start_line);
    for (offset, ch) in body.char_indices() {
        if ch != '&' {
            continue;
        }
        let mut cursor = offset + 1;
        while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor += 1;
        }
        let Some(after_mut) = body.get(cursor..).and_then(|rest| rest.strip_prefix("mut")) else {
            continue;
        };
        let after_mut_offset = body.len().saturating_sub(after_mut.len());
        if !bytes
            .get(after_mut_offset)
            .is_some_and(u8::is_ascii_whitespace)
        {
            continue;
        }
        cursor = after_mut_offset;
        while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
            cursor += 1;
        }
        let ident_len = body[cursor..]
            .chars()
            .take_while(|ch| crate::analysis::is_name_letter(ch) || *ch == '_')
            .map(char::len_utf8)
            .sum::<usize>();
        let Some(ident) = body.get(cursor..cursor + ident_len) else {
            continue;
        };
        if !is_simple_identifier(ident) {
            continue;
        }
        positions
            .entry(ident.to_string())
            .or_default()
            .push(locations.at(offset));
    }
    positions
}

fn push_invalidation(
    invalidations: &mut BTreeMap<String, Vec<SourcePosition>>,
    ident: &str,
    position: SourcePosition,
) {
    invalidations
        .entry(ident.to_string())
        .or_default()
        .push(position);
}

/// Source positions for a run of offsets in one text. Ascending offsets read
/// each line break once.
struct OffsetPositions<'a> {
    text: &'a str,
    start_line: usize,
    counted_to: usize,
    line_breaks: usize,
}

impl<'a> OffsetPositions<'a> {
    fn new(text: &'a str, start_line: usize) -> Self {
        Self {
            text,
            start_line,
            counted_to: 0,
            line_breaks: 0,
        }
    }

    fn at(&mut self, offset: usize) -> SourcePosition {
        let offset = offset.min(self.text.len());
        if offset < self.counted_to {
            (self.counted_to, self.line_breaks) = (0, 0);
        }
        self.line_breaks += self.text.as_bytes()[self.counted_to..offset]
            .iter()
            .filter(|byte| **byte == b'\n')
            .count();
        self.counted_to = offset;
        SourcePosition {
            line: self.start_line + self.line_breaks,
            column: column_at_offset(self.text, offset),
        }
    }
}

/// Column of `offset` in its line, counted after the line's indentation.
fn column_at_offset(text: &str, offset: usize) -> usize {
    let line_start = text[..offset].rfind('\n').map(|idx| idx + 1).unwrap_or(0);
    let line_end = text[offset..]
        .find('\n')
        .map(|idx| offset + idx)
        .unwrap_or(text.len());
    let raw_column = offset.saturating_sub(line_start);
    let leading = text[line_start..line_end]
        .bytes()
        .take_while(|b| b.is_ascii_whitespace())
        .count();
    raw_column.saturating_sub(leading)
}

fn call_position(call_line: usize, call_name: &str, call_text: &str) -> SourcePosition {
    let needle = format!("{call_name}(");
    let column = call_text
        .find(&needle)
        .or_else(|| call_text.find('('))
        .unwrap_or(0);
    SourcePosition {
        line: call_line,
        column,
    }
}

fn let_binding_ident(lhs: &str) -> Option<(&str, bool)> {
    let ident_part = lhs.split(':').next().unwrap_or(lhs).trim();
    let (ident, is_mut) = if let Some(rest) = ident_part.strip_prefix("mut ") {
        (rest.trim(), true)
    } else {
        (ident_part, false)
    };
    is_simple_identifier(ident).then_some((ident, is_mut))
}

/// Where a body binds a name again, by name. A test can hold thousands of
/// `let` lines, so the body is read once for all of its names rather than once
/// per name.
struct ShadowingPositions<'a> {
    non_simple_lets: BTreeMap<&'a str, Vec<SourcePosition>>,
    non_lets: BTreeMap<&'a str, Vec<SourcePosition>>,
}

impl<'a> ShadowingPositions<'a> {
    fn scan(body: &'a str, start_line: usize) -> Self {
        Self {
            non_simple_lets: non_simple_let_positions(body, start_line),
            non_lets: non_let_positions(body, start_line),
        }
    }

    /// `let` patterns other than a plain name, such as `let (a, b) = ..`.
    fn non_simple_lets(&self, ident: &str) -> &[SourcePosition] {
        positions_for(&self.non_simple_lets, ident)
    }

    /// `for`, `if let`, `while let`, closure and match-arm patterns.
    fn non_lets(&self, ident: &str) -> &[SourcePosition] {
        positions_for(&self.non_lets, ident)
    }

    fn rebinds(&self, ident: &str) -> bool {
        !self.non_simple_lets(ident).is_empty() || !self.non_lets(ident).is_empty()
    }
}

fn positions_for<'m>(
    positions: &'m BTreeMap<&str, Vec<SourcePosition>>,
    ident: &str,
) -> &'m [SourcePosition] {
    positions.get(ident).map_or(&[], Vec::as_slice)
}

fn non_simple_let_positions(body: &str, start_line: usize) -> BTreeMap<&str, Vec<SourcePosition>> {
    let mut positions: BTreeMap<&str, Vec<SourcePosition>> = BTreeMap::new();
    let mut locations = OffsetPositions::new(body, start_line);
    for start in find_all(body, "let ") {
        let after_let = &body[start + 4..];
        let stmt_end = top_level_semicolon(after_let).unwrap_or(after_let.len());
        let stmt = &after_let[..stmt_end];
        let Some(eq_idx) = first_single_eq(stmt) else {
            continue;
        };
        let lhs = &stmt[..eq_idx];
        if let_binding_ident(lhs).is_some() {
            continue;
        }
        let position = locations.at(start);
        for ident in word_tokens(lhs).collect::<BTreeSet<_>>() {
            positions.entry(ident).or_default().push(position);
        }
    }
    positions
}

fn extract_struct_literal_fields(rhs: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let rhs = rhs.trim();
    let Some(open) = rhs.find('{') else {
        return out;
    };
    if !rhs.ends_with('}') {
        return out;
    }
    let type_part = rhs[..open].trim();
    if type_part.is_empty()
        || !type_part.chars().all(|ch| {
            crate::analysis::is_name_letter(ch) || ch == '_' || ch == ':' || ch.is_whitespace()
        })
    {
        return out;
    }
    let Some(inner) = rhs[open..]
        .strip_prefix('{')
        .and_then(|text| text.strip_suffix('}'))
    else {
        return out;
    };
    for field in split_top_level(inner) {
        let Some((name, value)) = split_field_literal(&field) else {
            continue;
        };
        out.insert(name.to_string(), value.to_string());
    }
    out
}

fn split_field_literal(field: &str) -> Option<(&str, &str)> {
    let (name, value) = field.split_once(':')?;
    let name = name.trim();
    let value = value.trim();
    if !is_simple_identifier(name) || !looks_like_literal(value) {
        return None;
    }
    Some((name, value))
}

/// Positions of `name.field = ..` and compound assignments, by `name`.
fn field_write_positions(body: &str, start_line: usize) -> BTreeMap<&str, Vec<SourcePosition>> {
    let mut positions: BTreeMap<&str, Vec<SourcePosition>> = BTreeMap::new();
    let mut locations = OffsetPositions::new(body, start_line);
    for (dot, _) in body.match_indices('.') {
        let object_len = body[..dot].bytes().rev().take_while(is_word_byte).count();
        let after = &body[dot + 1..];
        let field_len = after.bytes().take_while(is_word_byte).count();
        if object_len > 0
            && field_len > 0
            && is_assignment_operator(after[field_len..].trim_start())
        {
            let start = dot - object_len;
            positions
                .entry(&body[start..dot])
                .or_default()
                .push(locations.at(start));
        }
    }
    positions
}

fn non_let_positions(body: &str, start_line: usize) -> BTreeMap<&str, Vec<SourcePosition>> {
    let mut positions: BTreeMap<&str, Vec<SourcePosition>> = BTreeMap::new();
    for (idx, line) in body.lines().enumerate() {
        let position = SourcePosition {
            line: start_line + idx,
            column: 0,
        };
        let patterns = for_patterns(line)
            .chain(let_patterns(line, "if let "))
            .chain(let_patterns(line, "while let "))
            .chain(closure_param_patterns(line))
            .chain(match_arm_pattern(line));
        for ident in patterns.flat_map(word_tokens).collect::<BTreeSet<_>>() {
            positions.entry(ident).or_default().push(position);
        }
    }
    positions
}

fn for_patterns(line: &str) -> impl Iterator<Item = &str> {
    let mut rest = line;
    std::iter::from_fn(move || {
        let after = &rest[rest.find("for ")? + 4..];
        let (pattern, tail) = after.split_at(after.find(" in ").unwrap_or(after.len()));
        rest = tail;
        Some(pattern)
    })
}

fn let_patterns<'a>(line: &'a str, prefix: &'static str) -> impl Iterator<Item = &'a str> {
    let mut rest = line;
    std::iter::from_fn(move || {
        let after = &rest[rest.find(prefix)? + prefix.len()..];
        let (pattern, tail) = after.split_at(first_single_eq(after).unwrap_or(after.len()));
        rest = tail;
        Some(pattern)
    })
}

fn closure_param_patterns(line: &str) -> impl Iterator<Item = &str> {
    let mut rest = line;
    std::iter::from_fn(move || {
        let (_, after) = rest.split_once('|')?;
        let (params, tail) = after.split_once('|')?;
        rest = tail;
        Some(params)
    })
}

fn match_arm_pattern(line: &str) -> Option<&str> {
    line.split_once("=>").map(|(pattern, _)| pattern)
}

fn is_word_byte(byte: &u8) -> bool {
    (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || *byte == b'_'
}

/// Every whole word in `text`: the names [`contains_identifier_token`] finds.
fn word_tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        .filter(|word| !word.is_empty())
}

fn contains_identifier_token(text: &str, ident: &str) -> bool {
    if ident.is_empty() {
        return false;
    }
    let bytes = text.as_bytes();
    let ident_bytes = ident.as_bytes();
    let mut start = 0;
    while let Some(rel) = text[start..].find(ident) {
        let abs = start + rel;
        let before_ok = abs == 0
            || bytes
                .get(abs - 1)
                .is_some_and(|b| !((b.is_ascii_alphanumeric() || !b.is_ascii()) || *b == b'_'));
        let after_idx = abs + ident_bytes.len();
        let after_ok = after_idx >= bytes.len()
            || bytes
                .get(after_idx)
                .is_some_and(|b| !((b.is_ascii_alphanumeric() || !b.is_ascii()) || *b == b'_'));
        if before_ok && after_ok {
            return true;
        }
        start = after_idx;
    }
    false
}

fn is_assignment_operator(text: &str) -> bool {
    if text.starts_with("==")
        || text.starts_with("=>")
        || text.starts_with(">=")
        || text.starts_with("<=")
    {
        return false;
    }
    text.starts_with('=')
        || ["+=", "-=", "*=", "/=", "%=", "&=", "|=", "^="]
            .iter()
            .any(|op| text.starts_with(op))
}

/// Parse `#[case(L, L, ...)]` attributes captured on the test fn,
/// plus the test fn's parameter names so a positional case literal
/// can be mapped to an identifier. Returns `(cases, param_names)`.
/// Read attrs from `TestFact.attrs` (populated by the parser-backed
/// index path); no filesystem reads.
fn extract_rstest_cases(test: &TestSummary) -> (Vec<Vec<String>>, Vec<String>) {
    let (cases, params) = extract_rstest_case_params(test);
    (cases, params.into_iter().map(|param| param.name).collect())
}

/// [`extract_rstest_cases`] with each case parameter's full header fact.
fn extract_rstest_case_params(test: &TestSummary) -> (Vec<Vec<String>>, Vec<FnParam>) {
    let mut cases: Vec<Vec<String>> = Vec::new();
    let mut is_rstest = false;
    let mut test_case_rows: Vec<Vec<String>> = Vec::new();
    let mut is_test_case = false;
    for attr in &test.attrs {
        if attr_matches_name_or_call(attr, "rstest") {
            is_rstest = true;
            continue;
        }
        if let Some(args) = test_case_attr_args(attr) {
            is_test_case = true;
            if let Some(row) = test_case_row_inputs(args) {
                test_case_rows.push(row);
            }
            continue;
        }
        if let Some(args) = rstest_case_attr_args(attr) {
            // `#[case]` without args - no scalar values to capture.
            if args.is_empty() {
                continue;
            }
            // Split on top-level commas.
            cases.push(split_top_level(args));
        }
    }
    if is_test_case {
        // A function that mixes `test_case` rows with rstest rows has no
        // single binding rule, so it binds nothing.
        if is_rstest || !cases.is_empty() {
            return (Vec::new(), Vec::new());
        }
        // A `#[should_panic]` function passes when its checks fail, and an
        // `#[ignore]` one does not run: no row input reaches a check.
        if test.attrs.iter().any(|attr| {
            let attr = attr.trim_start();
            attr.starts_with("#[should_panic") || attr.starts_with("#[ignore")
        }) {
            return (Vec::new(), Vec::new());
        }
        // `test_case` fills every parameter from the row, positionally; a
        // row whose cell count differs from the parameter count cannot be
        // aligned and binds nothing (the readable rows still do, since each
        // row is its own generated test).
        let params = extract_fn_params(&test.body);
        let rows = test_case_rows
            .into_iter()
            .filter(|row| row.len() == params.len())
            .collect::<Vec<_>>();
        if rows.is_empty() {
            return (Vec::new(), Vec::new());
        }
        return (rows, params);
    }
    if !is_rstest && cases.is_empty() {
        return (Vec::new(), Vec::new());
    }
    // rstest binds case values positionally to the `#[case]` parameters
    // only; the others are fixtures. Without any `#[case]` marker every
    // parameter counts, as before #4601. (Rows written inside the legacy
    // `#[rstest(a, case(..))]` attribute are not parsed, so they bind
    // nothing; named `#[case::name(..)]` rows bind like plain ones.)
    let params = extract_fn_params(&test.body);
    let params = if params.iter().any(|param| param.is_case) {
        params.into_iter().filter(|param| param.is_case).collect()
    } else {
        params
    };
    (cases, params)
}

fn test_case_bound_context(test: &TestSummary, ident: &str) -> Option<(Vec<Vec<String>>, usize)> {
    if !test.nested_fn_names.is_empty() {
        return None;
    }
    // The rows come first: reading them costs a look at the attributes, while
    // the binding counts below parse the whole body, once per argument asked.
    let (cases, params) = extract_rstest_case_params(test);
    let position = params.iter().position(|param| param.name == ident)?;
    if crate::analysis::syntax::fn_name_binding_count(&test.body, ident) != Some(1) {
        return None;
    }
    let cleaned = strip_comments_and_strings(&test.body);
    let rebound = find_all(&cleaned, "let ").into_iter().any(|start| {
        let after_let = &cleaned[start + 4..];
        let stmt = &after_let[..top_level_semicolon(after_let).unwrap_or(after_let.len())];
        let lhs = &stmt[..first_single_eq(stmt).unwrap_or(stmt.len())];
        let_binding_ident(lhs).is_some_and(|(name, _)| name == ident)
    }) || ShadowingPositions::scan(&cleaned, test.start_line).rebinds(ident);
    if rebound {
        return None;
    }
    if params[position].is_mut {
        return None;
    }
    Some((cases, position))
}

/// Number of rstest `#[case(..)]` / `#[case::name(..)]` rows on `test`.
pub(crate) fn rstest_case_row_count(test: &TestSummary) -> usize {
    let (cases, _) = extract_rstest_case_params(test);
    cases.len()
}

/// The raw `#[case]` cell bound to `ident` at `case_index`, when the
/// parameter passes the same fail-closed guards as [`test_case_bound_literals`].
pub(crate) fn test_case_bound_cell(
    test: &TestSummary,
    ident: &str,
    case_index: usize,
) -> Option<String> {
    let (cases, position) = test_case_bound_context(test, ident)?;
    cases
        .get(case_index)
        .and_then(|case| case.get(position))
        .map(|value| value.trim().to_string())
}

/// The values rstest `#[case(..)]` rows bind to the test parameter
/// `ident`, one per row, for the check-path activation stage (which can
/// promote a finding to `exposed`). Fails closed to no values when the
/// parameter is `mut` or anything in the body may rebind the name before
/// the owner call: a `let` (simple or pattern), a `for`, `if let` or
/// `while let` binding, a closure parameter or a match arm. A nested
/// `fn` item also binds nothing: an owner call inside it reads that fn's
/// own parameters, which the case rows do not bind.
pub(crate) fn test_case_bound_literals(test: &TestSummary, ident: &str) -> Vec<String> {
    let Some((cases, position)) = test_case_bound_context(test, ident) else {
        return Vec::new();
    };
    cases
        .iter()
        .filter_map(|case| case.get(position).map(|value| value.trim().to_string()))
        .collect()
}

/// The argument text of a `#[test_case(..)]` row from the `test_case` crate,
/// spelled `test_case`, `test_case::test_case` or `::test_case::test_case`.
fn test_case_attr_args(attr: &str) -> Option<&str> {
    let inner = attr_inner(attr)?;
    let open = inner.find('(')?;
    let path = inner[..open]
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    let path = path.strip_prefix("::").unwrap_or(&path);
    if path != "test_case" && path != "test_case::test_case" {
        return None;
    }
    inner[open + 1..].strip_suffix(')').map(str::trim)
}

/// The input cells of one `test_case` row: the comma-separated arguments
/// before its top-level `=> expectation` or `; "name"` suffix. `None` when the
/// row is unbalanced, has no arguments, its expectation or name marks the
/// generated test ignored (`=> ignore ..`, `inconclusive`), since an ignored
/// row's inputs never run, or its expectation is anything but one plain
/// literal (`=> panics`, `matches`, `with`, `using`, `it`). Commas, `=>` and `;` inside strings, chars or
/// brackets do not split.
fn test_case_row_inputs(args: &str) -> Option<Vec<String>> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut previous = '\0';
    let mut cells = Vec::new();
    let mut start = 0usize;
    // The inputs end at the one top-level `=>` or, without one, at the
    // `;` that starts the name; the name starts at the first top-level `;`
    // after either. Both are found outside strings and brackets.
    let mut arrow: Option<usize> = None;
    let mut semicolon: Option<usize> = None;
    for (at, character) in args.char_indices() {
        if let Some(open) = quote {
            if character == open && previous != '\\' {
                quote = None;
            }
            previous = if previous == '\\' { '\0' } else { character };
            continue;
        }
        match character {
            '"' | '\'' => quote = Some(character),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.checked_sub(1)?,
            ',' if depth == 0 && arrow.is_none() => {
                cells.push(args[start..at].trim().to_string());
                start = at + 1;
            }
            '>' if depth == 0 && previous == '=' => {
                if arrow.is_some() {
                    return None;
                }
                arrow = Some(at - 1);
            }
            ';' if depth == 0 => {
                semicolon = Some(at);
                break;
            }
            _ => {}
        }
        previous = character;
    }
    if quote.is_some() {
        return None;
    }
    let end = arrow.or(semicolon).unwrap_or(args.len());
    let suffix = &args[end..];
    if suffix
        .split(|character: char| !(crate::analysis::is_name_letter(character) || character == '_'))
        .any(|word| word == "ignore" || word == "inconclusive")
    {
        return None;
    }
    // Only a plain `=> literal` expectation keeps the body's own checks
    // meaning what they say. `=> panics` passes exactly when the body fails,
    // and `matches`/`with`/`using`/`it` hand the result to other code, so
    // such a row binds nothing.
    if let Some(arrow) = arrow {
        let expectation = args[arrow + 2..semicolon.unwrap_or(args.len())].trim();
        if !is_plain_row_expectation(expectation) {
            return None;
        }
    }
    cells.push(args[start..end].trim().to_string());
    if cells.iter().any(String::is_empty) {
        return None;
    }
    Some(cells)
}

/// A `test_case` expectation that is one plain literal: a boolean, a number
/// (optionally negated, with a suffix) or a string with no quote or escape.
fn is_plain_row_expectation(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let number = digits.chars().next().is_some_and(|c| c.is_ascii_digit())
        && digits
            .chars()
            .all(|c| crate::analysis::is_name_letter(c) || c == '_' || c == '.');
    let quoted = text.len() >= 2
        && text.starts_with('"')
        && text.ends_with('"')
        && !text[1..text.len() - 1].contains(['"', '\\']);
    number || quoted || text == "true" || text == "false"
}

fn attr_matches_name_or_call(attr: &str, name: &str) -> bool {
    let Some(inner) = attr_inner(attr) else {
        return false;
    };
    if inner == name {
        return true;
    }
    attr_call_args(attr, name).is_some()
}

fn attr_call_args<'a>(attr: &'a str, name: &str) -> Option<&'a str> {
    let inner = attr_inner(attr)?;
    let rest = inner.strip_prefix(name)?.trim_start();
    let args = rest.strip_prefix('(')?.strip_suffix(')')?.trim();
    Some(args)
}

/// Arguments of an rstest case row: `#[case(..)]` or its named form
/// `#[case::description(..)]`, which rstest documents for readable test
/// names and which carries the same positional row.
fn rstest_case_attr_args(attr: &str) -> Option<&str> {
    if let Some(args) = attr_call_args(attr, "case") {
        return Some(args);
    }
    let inner = attr_inner(attr)?;
    let open = inner.find('(')?;
    // A path may be spaced (`case :: equal`), as the syntax reader accepts.
    let path = inner[..open]
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect::<String>();
    let description = path.strip_prefix("case::")?;
    let identifier = description.strip_prefix("r#").unwrap_or(description);
    let mut chars = identifier.chars();
    let starts = chars.next().is_some_and(|c| c == '_' || c.is_alphabetic());
    if !starts || !chars.all(|c| c == '_' || crate::analysis::is_name_letter(c)) {
        return None;
    }
    let args = inner[open..].strip_prefix('(')?.strip_suffix(')')?.trim();
    Some(args)
}

fn attr_inner(attr: &str) -> Option<&str> {
    let inner = attr.trim().strip_prefix("#[")?.strip_suffix(']')?.trim();
    Some(inner)
}

/// Pull parameter names out of a `fn name(p1: T, p2: T, ...)` header.
/// Test bodies start at the `fn` keyword, so the parameter list is
/// always present on the first non-attr line. Best-effort: skip
/// `&self` / `self` and reject anything not identifier-shaped.
fn extract_fn_param_names(body: &str) -> Vec<String> {
    extract_fn_params(body)
        .into_iter()
        .filter(|param| !param.name.is_empty())
        .map(|param| param.name)
        .collect()
}

/// One parameter of a test fn header: its name and whether it carries
/// rstest's `#[case]` attribute.
struct FnParam {
    name: String,
    is_case: bool,
    is_mut: bool,
    /// rstest injects this parameter from a `#[fixture]`: it carries no
    /// attribute, or only `#[from(..)]` / `#[with(..)]`.
    is_fixture: bool,
}

/// Parameters of the `fn` header in `body`. Parameter attributes
/// (`#[case] x: u32`, `#[values(1, 2)] y: u8`) are stripped before the
/// name is read, and the list ends at the parenthesis that balances the
/// opening one, so an attribute's own arguments never cut it short.
fn extract_fn_params(body: &str) -> Vec<FnParam> {
    let Some(open) = body.find('(') else {
        return Vec::new();
    };
    let after = &body[open + 1..];
    let mut depth = 0usize;
    let mut close = None;
    for (at, character) in after.char_indices() {
        match character {
            '(' | '[' => depth += 1,
            ')' if depth == 0 => {
                close = Some(at);
                break;
            }
            ')' | ']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    let Some(close) = close else {
        return Vec::new();
    };
    let raw = &after[..close];
    let mut out = Vec::new();
    for part in split_top_level(raw) {
        let mut part = part.trim();
        let mut is_case = false;
        let mut is_fixture = true;
        while let Some(rest) = part.strip_prefix("#[") {
            let Some(end) = balanced_attribute_end(rest) else {
                break;
            };
            let attribute = rest[..end].trim();
            is_case |= attribute == "case" || attribute == "rstest::case";
            is_fixture &= ["from", "with"].iter().any(|fixture| {
                attribute
                    .strip_prefix(fixture)
                    .is_some_and(|rest| rest.trim_start().starts_with('('))
            });
            part = rest[end + 1..].trim_start();
        }
        if part.is_empty() || part == "self" || part.starts_with("&self") {
            continue;
        }
        let ident = part.split(':').next().unwrap_or(part).trim();
        let is_mut = ident.starts_with("mut ");
        let ident = ident.strip_prefix("mut ").unwrap_or(ident).trim();
        // A pattern parameter (`ref x`, `(a, b)`) keeps its position with an
        // empty name, so later case columns stay aligned; nothing binds it.
        out.push(FnParam {
            name: if is_simple_identifier(ident) {
                ident.to_string()
            } else {
                String::new()
            },
            is_case,
            is_mut,
            is_fixture,
        });
    }
    out
}

/// Names of the fixture-injected parameters of an `#[rstest]` test: rstest
/// fills each from the `#[fixture]` of that name (or the one `#[from(..)]`
/// names), whose value ripr does not read at the call site (#15343).
pub(crate) fn rstest_fixture_parameters(test: &TestSummary) -> Vec<String> {
    // Only a bare `#[rstest]`: the legacy `#[rstest(a, case(..))]` form
    // binds its named parameters from its own rows.
    if !test.attrs.iter().any(|attr| {
        attr_inner(attr) == Some("rstest") || attr_inner(attr) == Some("rstest::rstest")
    }) {
        return Vec::new();
    }
    let params = extract_fn_params(&test.body);
    // Without a `#[case]` marker, case rows bind every parameter
    // positionally (see `extract_rstest_case_params`), so none is a fixture.
    let has_rows = test.attrs.iter().any(|attr| {
        attr_call_args(attr, "case").is_some()
            || attr_inner(attr).is_some_and(|inner| inner.starts_with("case::"))
    });
    if has_rows && !params.iter().any(|param| param.is_case) {
        return Vec::new();
    }
    params
        .into_iter()
        .filter(|param| param.is_fixture && !param.name.is_empty())
        .map(|param| param.name)
        .collect()
}

/// Offset of the `]` closing an attribute whose `#[` was already
/// consumed, skipping brackets nested in its arguments (`vec![1]`).
fn balanced_attribute_end(rest: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (at, character) in rest.char_indices() {
        match character {
            '[' => depth += 1,
            ']' if depth == 0 => return Some(at),
            ']' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// `for (a, b) in [(L, L), ...] { ... }` and
/// `for &(a, b) in &[(L, L), ...] { ... }` shapes. Each named
/// destructure component maps to the column of literals across the
/// table rows (literal tuple tables only, no macros, no runtime-built
/// vectors).
fn extract_table_bindings(body: &str) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for cap in scan_for_table_loops(body) {
        for (col, idents) in cap.idents.iter().enumerate() {
            for row in &cap.rows {
                if let Some(value) = row.get(col)
                    && let Some(ident) = idents
                    && is_simple_identifier(ident)
                {
                    out.entry(ident.clone()).or_default().push(value.clone());
                }
            }
        }
    }
    out
}

struct TableLoopCapture {
    /// Names per column. `None` when the destructure component is
    /// `_` or otherwise not a simple identifier.
    idents: Vec<Option<String>>,
    /// Each row's column values.
    rows: Vec<Vec<String>>,
}

/// Find every `for PATTERN in [...]` shape with literal-tuple rows.
/// Best-effort syntactic scan - does not handle macro tables, fn
/// calls returning Vec, or anything beyond inline literal arrays.
fn scan_for_table_loops(body: &str) -> Vec<TableLoopCapture> {
    let mut out = Vec::new();
    for line_start in find_all(body, "for ") {
        let after_for = &body[line_start + 4..];
        let Some(in_idx) = after_for.find(" in ") else {
            continue;
        };
        let pattern = after_for[..in_idx].trim();
        let after_in = after_for[in_idx + 4..].trim_start();
        // Allow optional leading `&` or `&[`.
        let after_in = after_in.strip_prefix('&').unwrap_or(after_in);
        let after_in = after_in.trim_start();
        // Pattern must be a tuple destructure: `(a, b, c)` or
        // `&(a, b, c)`.
        let pattern = pattern.strip_prefix('&').unwrap_or(pattern).trim();
        let Some(pattern_inner) = pattern.strip_prefix('(').and_then(|s| s.strip_suffix(')'))
        else {
            continue;
        };
        let idents: Vec<Option<String>> = split_top_level(pattern_inner)
            .into_iter()
            .map(|p| {
                let p = p.trim();
                if p == "_" || p.is_empty() {
                    None
                } else if is_simple_identifier(p) {
                    Some(p.to_string())
                } else {
                    None
                }
            })
            .collect();
        if idents.is_empty() || idents.iter().all(|i| i.is_none()) {
            continue;
        }
        // RHS must start with `[` (array of tuples).
        let Some(arr_inner) = balanced_bracket_contents(after_in, '[', ']') else {
            continue;
        };
        let mut rows: Vec<Vec<String>> = Vec::new();
        for row_text in split_top_level_at_brackets(arr_inner) {
            let row_text = row_text.trim();
            // Each row should be `(L, L, ...)`.
            let Some(row_inner) = row_text.strip_prefix('(').and_then(|s| s.strip_suffix(')'))
            else {
                continue;
            };
            let parts = split_top_level(row_inner);
            if parts.len() != idents.len() {
                continue;
            }
            if !parts.iter().all(|p| looks_like_literal(p.trim())) {
                continue;
            }
            rows.push(parts.into_iter().map(|p| p.trim().to_string()).collect());
        }
        if !rows.is_empty() {
            out.push(TableLoopCapture { idents, rows });
        }
    }
    out
}

struct BuilderCallCapture {
    method: String,
    arg: String,
    line: usize,
}

/// Find every `.method_name(LITERAL_OR_EXPR)` segment in the test
/// body. The caller filters by name alignment before counting the
/// value as observed.
fn scan_builder_calls(body: &str) -> Vec<BuilderCallCapture> {
    let mut out = Vec::new();
    let bytes = body.as_bytes();
    let mut line: usize = 1;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        if bytes[i] != b'.' {
            i += 1;
            continue;
        }
        // After `.`: identifier, then `(`.
        let name_start = i + 1;
        let mut name_end = name_start;
        while name_end < bytes.len()
            && ((bytes[name_end].is_ascii_alphanumeric() || !bytes[name_end].is_ascii())
                || bytes[name_end] == b'_')
        {
            name_end += 1;
        }
        if name_end == name_start || name_end >= bytes.len() || bytes[name_end] != b'(' {
            i += 1;
            continue;
        }
        let method = &body[name_start..name_end];
        // Find matching `)`.
        let arg_start = name_end + 1;
        let mut depth: i32 = 1;
        let mut j = arg_start;
        while j < bytes.len() && depth > 0 {
            match bytes[j] {
                b'(' => depth += 1,
                b')' => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                break;
            }
            j += 1;
        }
        if depth != 0 {
            break;
        }
        let arg = &body[arg_start..j];
        out.push(BuilderCallCapture {
            method: method.to_string(),
            arg: arg.to_string(),
            line,
        });
        i = j + 1;
    }
    out
}

/// Pull literals out of a builder arg expression. A bare literal
/// returns `[itself]`; nested expressions yield empty.
fn extract_inner_literals(arg: &str) -> Vec<String> {
    let trimmed = arg.trim().trim_end_matches([',', ';']);
    if looks_like_literal(trimmed) {
        return vec![trimmed.to_string()];
    }
    Vec::new()
}

/// Strip `Some(x)` / `Ok(x)` / `Err(x)` to the inner expression.
/// Returns the inner text (trimmed). One level only.
fn unwrap_option_or_result(text: &str) -> Option<String> {
    for ctor in ["Some(", "Ok(", "Err("] {
        if let Some(rest) = text.strip_prefix(ctor)
            && let Some(inner) = rest.strip_suffix(')')
        {
            return Some(inner.trim().to_string());
        }
    }
    None
}

/// Strip simple path literal constructors to the inner expression.
/// Returns the inner text (trimmed). One level only.
fn unwrap_path_literal_constructor(text: &str, facts: &ValueEnvFacts) -> Option<String> {
    let trimmed = text.trim();
    for (ctor, allowed) in [
        ("Path::new(", facts.bare_std_path_imported),
        ("std::path::Path::new(", true),
        ("::std::path::Path::new(", true),
        ("PathBuf::from(", facts.bare_std_path_buf_imported),
        ("std::path::PathBuf::from(", true),
        ("::std::path::PathBuf::from(", true),
    ] {
        if !allowed {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix(ctor)
            && let Some(inner) = rest.strip_suffix(')')
        {
            let inner = inner.trim();
            if looks_like_literal(inner) {
                return Some(inner.to_string());
            }
        }
    }
    None
}

fn unwrap_shared_borrow(text: &str) -> Option<&str> {
    let rest = text.trim().strip_prefix('&')?.trim_start();
    if rest.starts_with("mut ") {
        return None;
    }
    (!rest.is_empty()).then_some(rest)
}

fn looks_like_literal(expr: &str) -> bool {
    let trimmed = expr.trim().trim_end_matches([',', ';']);
    if trimmed.is_empty() {
        return false;
    }
    // String / char literal.
    if trimmed.starts_with('"') || trimmed.starts_with('\'') {
        return true;
    }
    // Numeric literal (with optional negative sign, `_`, and float `.`).
    let body = trimmed.strip_prefix('-').unwrap_or(trimmed);
    if !body.is_empty()
        && body.chars().next().is_some_and(|c| c.is_ascii_digit())
        && body
            .chars()
            .all(|c| c.is_ascii_digit() || c == '_' || c == '.')
    {
        return true;
    }
    // bool, None - emit as their token text.
    if matches!(trimmed, "true" | "false" | "None") {
        return true;
    }
    // Path-shaped enum literal, e.g. `Color::Red` or
    // `MyError::ParseError`. Same shape `scalar_values` already accepts.
    if trimmed.contains("::")
        && trimmed
            .chars()
            .all(|c| crate::analysis::is_name_letter(c) || c == '_' || c == ':')
    {
        return true;
    }
    false
}

fn field_projection(expr: &str) -> Option<(&str, &str)> {
    let (object, field) = expr.trim().split_once('.')?;
    if field.contains('.') {
        return None;
    }
    let object = object.trim();
    let field = field.trim();
    if is_simple_identifier(object) && is_simple_identifier(field) {
        Some((object, field))
    } else {
        None
    }
}

fn is_simple_identifier(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .next()
            .is_some_and(|c| c.is_alphabetic() || c == '_')
        && text
            .chars()
            .all(|c| crate::analysis::is_name_letter(c) || c == '_')
}

/// Split text on top-level commas (depth 0 of `()`/`[]`/`{}`).
fn split_top_level(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth: i32 = 0;
    let mut start = 0;
    let bytes = text.as_bytes();
    for i in 0..bytes.len() {
        match bytes[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                out.push(text[start..i].to_string());
                start = i + 1;
            }
            _ => {}
        }
    }
    if start <= text.len() {
        let tail = text[start..].trim();
        if !tail.is_empty() {
            out.push(tail.to_string());
        }
    }
    out
}

/// Split a bracket-delimited table on top-level row commas (depth 0
/// outside the surrounding `[`/`]`). Tuples nest brackets so we count
/// `(`/`)` as depth too.
fn split_top_level_at_brackets(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth: i32 = 0;
    let mut start = 0;
    let bytes = text.as_bytes();
    for i in 0..bytes.len() {
        match bytes[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                out.push(&text[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    if start <= text.len() {
        out.push(&text[start..]);
    }
    out
}

/// Find the contents inside the next balanced `open`...`close` pair
/// in `text`, starting from offset 0. Returns `None` if no balanced
/// pair exists.
fn balanced_bracket_contents(text: &str, open: char, close: char) -> Option<&str> {
    let bytes = text.as_bytes();
    let open_b = open as u8;
    let close_b = close as u8;
    let start = bytes.iter().position(|&b| b == open_b)?;
    let mut depth: i32 = 0;
    for i in start..bytes.len() {
        if bytes[i] == open_b {
            depth += 1;
        } else if bytes[i] == close_b {
            depth -= 1;
            if depth == 0 {
                return Some(&text[start + 1..i]);
            }
        }
    }
    None
}

fn find_all(haystack: &str, needle: &str) -> Vec<usize> {
    let mut out = Vec::new();
    let mut start = 0;
    while let Some(idx) = haystack[start..].find(needle) {
        let abs = start + idx;
        // Word-boundary check: previous char must not be alpha/_
        // (avoids `before_for` matching `for `).
        let ok = abs == 0
            || haystack
                .as_bytes()
                .get(abs - 1)
                .is_some_and(|b| !((b.is_ascii_alphanumeric() || !b.is_ascii()) || *b == b'_'));
        if ok {
            out.push(abs);
        }
        start = abs + 1;
    }
    out
}

fn identifier_tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if crate::analysis::is_name_letter(ch) || ch == '_' {
            current.push(ch);
        } else {
            if !current.is_empty() && current.len() > 2 {
                out.push(current.clone());
            }
            current.clear();
        }
    }
    if !current.is_empty() && current.len() > 2 {
        out.push(current);
    }
    out
}

fn builder_method_matches_allowed(
    method: &str,
    allowed: &std::collections::BTreeSet<String>,
) -> bool {
    allowed.iter().any(|token| {
        method == token
            || method.strip_prefix("with_") == Some(token.as_str())
            || method.strip_prefix("set_") == Some(token.as_str())
            || method
                .strip_suffix(token.as_str())
                .is_some_and(|prefix| prefix.ends_with('_'))
            || method
                .strip_prefix(token.as_str())
                .is_some_and(|suffix| suffix.starts_with('_'))
    })
}

/// Drop `//` line-comment tails and replace string-literal contents
/// with empty text, so binding scans don't pick up `// let x = 1;`
/// or string-embedded names. Only a `//` outside a string literal starts
/// a comment: a URL such as `"http://example"` must not truncate the
/// line, or a binding after it would vanish from the scan. Mirrors the
/// helper added in `analysis/related-test-precision-v1` for
/// `import_path_affinity`.
fn strip_comments_and_strings(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    for raw_line in source.lines() {
        let mut in_string = false;
        let mut escaped = false;
        for (idx, ch) in raw_line.char_indices() {
            if in_string {
                if escaped {
                    escaped = false;
                    continue;
                }
                match ch {
                    '\\' => escaped = true,
                    '"' => {
                        in_string = false;
                        out.push('"');
                    }
                    _ => {}
                }
                continue;
            }
            if ch == '"' {
                in_string = true;
                out.push('"');
                continue;
            }
            if ch == '/' && raw_line[idx..].starts_with("//") {
                break;
            }
            out.push(ch);
        }
        out.push('\n');
    }
    out
}

mod owner_scope;
pub(crate) use owner_scope::{ConstantSpelling, owner_scoped_constant};

#[cfg(test)]
mod tests;
