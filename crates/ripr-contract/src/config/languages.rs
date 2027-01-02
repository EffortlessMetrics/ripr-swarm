//! Per-language repository configuration the preview adapters read.
//!
//! The facade parses `ripr.toml` and fills these; an adapter only reads
//! them, so they sit below it (#14199).

/// `[languages.python]` repository configuration.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PythonLanguageConfig {
    /// Exact normalized repository-relative Python paths admitted past the
    /// built-in excluded-directory conventions (#7386).
    pub handwritten_files: Vec<String>,
    /// Additional repository-relative globs omitted from Python preview indexing
    /// (#5380).
    pub excluded_file_patterns: Vec<String>,
}

/// `[languages.typescript]` repository configuration.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TypescriptLanguageConfig {
    /// Exact normalized repository-relative TypeScript/JavaScript paths
    /// admitted past the built-in excluded-directory conventions (#7386).
    pub handwritten_files: Vec<String>,
    /// Additional repository-relative globs omitted from TypeScript preview
    /// indexing (#5380).
    pub excluded_file_patterns: Vec<String>,
}
