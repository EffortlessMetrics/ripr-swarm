use serde::de::{MapAccess, Visitor, value::MapAccessDeserializer};
use serde::{Deserialize, Deserializer};

/// Local package, test variant or test main. Failed packages can lack a name
/// or directory. Preserve their diagnostics and the original stream order.
#[non_exhaustive]
#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct GoListPackage {
    /// Go import path, including the original test-variant spelling.
    pub import_path: String,
    /// Declared package name, when available.
    pub name: Option<String>,
    /// Concrete directory reported by the tool.
    pub dir: Option<String>,
    /// Package for which this test variant is built.
    pub for_test: Option<String>,
    /// Module information as reported by the tool.
    #[serde(default, deserialize_with = "optional_object")]
    pub module: Option<GoListModule>,
    /// Go source files selected for this package.
    #[serde(default)]
    pub go_files: Vec<String>,
    /// Selected source files that import C.
    #[serde(default)]
    pub cgo_files: Vec<String>,
    /// Files used by tests in the package.
    #[serde(default)]
    pub test_go_files: Vec<String>,
    /// Files used by the external test package.
    #[serde(default)]
    pub x_test_go_files: Vec<String>,
    /// Files rejected by the Go tool.
    #[serde(default)]
    pub invalid_go_files: Vec<String>,
    /// Go files omitted by the selected build context.
    #[serde(default)]
    pub ignored_go_files: Vec<String>,
    /// Whether Go marked this package incomplete.
    #[serde(default)]
    pub incomplete: bool,
    /// Error reported for this record.
    #[serde(default, deserialize_with = "optional_object")]
    pub error: Option<GoListError>,
    /// Errors reported while loading dependencies.
    #[serde(default, deserialize_with = "object_list")]
    pub deps_errors: Vec<GoListError>,
}

/// Concrete module metadata from a package row.
#[non_exhaustive]
#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct GoListModule {
    /// Reported module path.
    pub path: String,
    /// Concrete directory reported by the tool.
    pub dir: Option<String>,
    /// Concrete path to the reported module file.
    pub go_mod: Option<String>,
    /// Whether this is a main module.
    #[serde(default)]
    pub main: bool,
    /// Error reported for this record.
    #[serde(default, deserialize_with = "optional_object")]
    pub error: Option<GoListError>,
}

/// Raw package or module diagnostic.
#[non_exhaustive]
#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct GoListError {
    /// Diagnostic text, potentially containing concrete paths.
    pub err: String,
    /// Source position reported by Go.
    pub pos: Option<String>,
    /// Import chain retained from the diagnostic, when present.
    #[serde(default)]
    pub import_stack: Option<Vec<String>>,
}

// Serde structs also accept positional arrays. Go emits named objects at
// these positions; an array must never become a package/module diagnostic.
struct Object<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ObjectVisitor<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for ObjectVisitor<T> {
            type Value = Object<T>;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a JSON object")
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                T::deserialize(MapAccessDeserializer::new(map)).map(Object)
            }
        }
        deserializer.deserialize_map(ObjectVisitor(std::marker::PhantomData))
    }
}

fn optional_object<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    Ok(Option::<Object<T>>::deserialize(deserializer)?.map(|value| value.0))
}

fn object_list<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<GoListError>, D::Error> {
    let entries = Vec::<Object<GoListError>>::deserialize(deserializer)?;
    Ok(entries.into_iter().map(|value| value.0).collect())
}
