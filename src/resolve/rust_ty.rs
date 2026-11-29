//! The resolver's model of a Rust value's type.

use super::model::SymId;

/// The type of a value, as far as the index can tell.
#[derive(Debug, Clone, PartialEq)]
pub enum Ty {
    /// A type defined in the repository.
    Sym {
        sym: SymId,
        args: Vec<Ty>,
    },
    /// An enum variant used as a pattern or constructor base.
    Variant {
        owner: SymId,
        name: String,
    },
    /// Known only through trait bounds (`T: Trait`, `impl Trait`, `dyn Trait`).
    Bound(Vec<Ty>),
    /// A type defined outside the repository.
    External {
        name: String,
        args: Vec<Ty>,
    },
    Tuple(Vec<Ty>),
    Unknown,
}

impl Ty {
    pub fn external(name: &str, args: Vec<Ty>) -> Self {
        Ty::External {
            name: name.to_string(),
            args,
        }
    }
}
