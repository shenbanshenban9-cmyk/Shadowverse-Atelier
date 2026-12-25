//! Bounded UnityFS and little-endian SerializedFile v22 editors.
mod binary;
pub mod bundle;
pub mod flattener;
pub mod serialized;
pub mod strings;
pub mod type_tree;

pub use bundle::{BundleArchive, BundleCompression, BundleEntry};
pub use flattener::{flatten_bundle, validate_references};
pub use serialized::{replace_aligned_string, ClassId, SerializedFile};
pub use type_tree::{
    collect_pptrs, parse_schema, read_tree, visit_pptrs_mut, write_tree, TreeValue, TypeNode,
};

pub type Result<T> = std::result::Result<T, Error>;
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid Unity data: {0}")]
    Invalid(&'static str),
    #[error("Unity limit exceeded: {0}")]
    Limit(&'static str),
    #[error("out of bounds at offset {0}")]
    Bounds(usize),
    #[error("unsupported compression mode {0}")]
    Compression(u32),
    #[error("invalid UTF-8: {0}")]
    Utf8(#[from] std::str::Utf8Error),
    #[error("missing field {0}")]
    Field(String),
    #[error("missing object {0}")]
    Object(i64),
    #[error("unresolved reference ({0}, {1})")]
    Reference(i32, i64),
    #[error("numeric value out of range")]
    Range(#[from] std::num::TryFromIntError),
}
