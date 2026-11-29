//! What the resolver knows about Rust's standard library: which names need
//! no import, which wrapper types pass method calls through to their
//! contents, and what common methods return.
//!
//! This is knowledge of `std`, not of any indexed repository.

use super::rust_ty::Ty;

/// Types, functions and crates every module can name without importing.
const PRELUDE: &[&str] = &[
    // Crates
    "std",
    "core",
    "alloc",
    "proc_macro",
    "test",
    // Prelude types and traits
    "Option",
    "Some",
    "None",
    "Result",
    "Ok",
    "Err",
    "Vec",
    "String",
    "Box",
    "ToString",
    "ToOwned",
    "Clone",
    "Copy",
    "Send",
    "Sync",
    "Sized",
    "Drop",
    "Fn",
    "FnMut",
    "FnOnce",
    "AsRef",
    "AsMut",
    "Into",
    "From",
    "Default",
    "Iterator",
    "Extend",
    "IntoIterator",
    "DoubleEndedIterator",
    "ExactSizeIterator",
    "Eq",
    "PartialEq",
    "Ord",
    "PartialOrd",
    "TryFrom",
    "TryInto",
    "FromIterator",
    "Debug",
    "Display",
    "Unpin",
    "Future",
    "IntoFuture",
    // Prelude functions
    "drop",
    "panic",
    "unreachable",
    "todo",
    "unimplemented",
    // Primitive types
    "bool",
    "char",
    "str",
    "u8",
    "u16",
    "u32",
    "u64",
    "u128",
    "usize",
    "i8",
    "i16",
    "i32",
    "i64",
    "i128",
    "isize",
    "f32",
    "f64",
];

pub fn is_prelude_or_std(name: &str) -> bool {
    PRELUDE.contains(&name)
}

/// Pointer-like wrappers: method calls and field accesses reach the wrapped
/// value through `Deref` (or, for `&`, directly).
const DEREF_WRAPPERS: &[&str] = &[
    "&",
    "Box",
    "Rc",
    "Arc",
    "Cow",
    "Ref",
    "RefMut",
    "MutexGuard",
    "RwLockReadGuard",
    "RwLockWriteGuard",
    "Pin",
    "ManuallyDrop",
    "LazyLock",
    "Lazy",
    "NonNull",
];

/// Last segment of an external type's path: `std::io::Error` → `Error`.
pub fn short(name: &str) -> &str {
    name.rsplit("::").next().unwrap_or(name)
}

pub fn is_deref_wrapper(name: &str) -> bool {
    DEREF_WRAPPERS.contains(&short(name))
}

/// Iterator adaptors that yield what the iterator they wrap yields.
const ITERATOR_ADAPTORS: &[&str] = &[
    "Peekable",
    "Rev",
    "Skip",
    "Take",
    "Cloned",
    "Copied",
    "Fuse",
    "StepBy",
    "Chain",
    "Cycle",
    "SkipWhile",
    "TakeWhile",
    "Filter",
    "Inspect",
];

pub fn is_iterator_adaptor(name: &str) -> bool {
    ITERATOR_ADAPTORS.contains(&short(name))
}

/// Methods of comparison, formatting and conversion traits that every smart
/// pointer implements itself by delegating to its contents. Method lookup
/// finds the pointer's own implementation before it dereferences.
const DELEGATED_BY_POINTERS: &[&str] = &[
    "clone",
    "clone_from",
    "fmt",
    "eq",
    "ne",
    "partial_cmp",
    "lt",
    "le",
    "gt",
    "ge",
    "cmp",
    "hash",
    "as_ref",
    "as_mut",
    "borrow",
    "borrow_mut",
    "to_owned",
];

/// Methods a wrapper provides itself, so they are not forwarded to its
/// contents.
pub fn wrapper_owns(wrapper: &str, method: &str) -> bool {
    match short(wrapper) {
        // A plain reference adds no methods: `(&x).clone()` is `X::clone`.
        "&" => false,
        "Box" => {
            DELEGATED_BY_POINTERS.contains(&method)
                || matches!(
                    method,
                    // Error, Iterator, io and Future are implemented for
                    // `Box<T>` by forwarding.
                    "description"
                        | "cause"
                        | "source"
                        | "provide"
                        | "next"
                        | "size_hint"
                        | "nth"
                        | "last"
                        | "next_back"
                        | "nth_back"
                        | "len"
                        | "is_empty"
                        | "read"
                        | "read_exact"
                        | "read_to_end"
                        | "read_to_string"
                        | "read_vectored"
                        | "write"
                        | "write_all"
                        | "write_vectored"
                        | "flush"
                        | "fill_buf"
                        | "consume"
                        | "read_line"
                        | "read_until"
                        | "seek"
                        | "poll"
                        | "call"
                        | "call_mut"
                        | "call_once"
                        | "downcast"
                        | "leak"
                        | "into_raw"
                        | "into_pin"
                )
        }
        "Rc" | "Arc" => {
            DELEGATED_BY_POINTERS.contains(&method)
                || matches!(method, "description" | "cause" | "source" | "downgrade")
        }
        "Cow" => {
            DELEGATED_BY_POINTERS.contains(&method)
                || matches!(method, "into_owned" | "to_mut" | "is_borrowed" | "is_owned")
        }
        "Pin" => {
            DELEGATED_BY_POINTERS.contains(&method)
                || matches!(
                    method,
                    "get_ref" | "get_mut" | "into_inner" | "poll" | "set"
                )
        }
        "ManuallyDrop" => DELEGATED_BY_POINTERS.contains(&method),
        "Ref" | "RefMut" | "MutexGuard" | "RwLockReadGuard" | "RwLockWriteGuard" | "LazyLock"
        | "Lazy" => method == "fmt",
        _ => false,
    }
}

/// Look through pointer layers to a container of the given name and return
/// what it holds: `Arc<Mutex<T>>` and `"Mutex"` give `T`.
fn held_by(ty: &Ty, container: &str) -> Option<Ty> {
    match ty {
        Ty::External { name, args } if short(name) == container => {
            Some(args.first().cloned().unwrap_or(Ty::Unknown))
        }
        Ty::External { name, args } if is_deref_wrapper(name) => {
            args.first().and_then(|inner| held_by(inner, container))
        }
        _ => None,
    }
}

/// The receiver with pointer layers removed.
fn pointee(ty: &Ty) -> &Ty {
    match ty {
        Ty::External { name, args } if is_deref_wrapper(name) => {
            args.first().map(pointee).unwrap_or(ty)
        }
        other => other,
    }
}

/// Associated functions that build a value of the type they are called on.
pub fn is_constructor_name(name: &str) -> bool {
    matches!(
        name,
        "new"
            | "default"
            | "with_capacity"
            | "from"
            | "from_iter"
            | "from_str"
            | "new_in"
            | "empty"
            | "from_utf8_lossy"
            | "from_utf8_unchecked"
            | "from_raw_parts"
    )
}

/// Result type of a standard-library method called on `receiver`.
/// `payload` gives what a wrapper contains.
pub fn method_result(name: &str, receiver: &Ty, payload: &dyn Fn(&Ty) -> Ty) -> Ty {
    let same = || receiver.clone();
    let option_of_payload = || Ty::external("Option", vec![payload(receiver)]);
    let base = pointee(receiver);
    // A value known only by a conversion bound converts to the bound's
    // argument: `p.as_ref()` with `P: AsRef<Glob>` is a `Glob`.
    if let Ty::Bound(bounds) = base {
        let wanted = match name {
            "as_ref" => "AsRef",
            "as_mut" => "AsMut",
            "borrow" => "Borrow",
            "borrow_mut" => "BorrowMut",
            "into" => "Into",
            _ => "",
        };
        for bound in bounds {
            if let Ty::External {
                name: trait_name,
                args,
            } = bound
            {
                if !wanted.is_empty() && short(trait_name) == wanted {
                    return args.first().cloned().unwrap_or(Ty::Unknown);
                }
            }
        }
        return match name {
            "clone" | "by_ref" | "to_owned" => same(),
            _ => Ty::Unknown,
        };
    }
    let base_name = match base {
        Ty::External { name, .. } => short(name),
        _ => "",
    };
    let base_args: &[Ty] = match base {
        Ty::External { args, .. } => args,
        _ => &[],
    };
    let is_map = matches!(base_name, "HashMap" | "BTreeMap" | "IndexMap");
    match name {
        // Take the contents out of an `Option`, `Result` or cell.
        "unwrap" | "expect" | "unwrap_or" | "unwrap_or_else" | "unwrap_or_default"
        | "unwrap_unchecked" | "into_inner" | "get_or_insert_with" | "get_or_insert" => {
            match base_name {
                "Option" | "Result" | "Poll" | "Mutex" | "RwLock" | "RefCell" | "Cell"
                | "OnceCell" | "OnceLock" => payload(base),
                _ => Ty::Unknown,
            }
        }
        "upgrade" => Ty::external("Option", vec![payload(base)]),
        // A lock that can be poisoned yields a guard that derefs to the data.
        "lock" | "try_lock" => match held_by(receiver, "Mutex") {
            Some(held) => Ty::external("Result", vec![Ty::external("MutexGuard", vec![held])]),
            None => Ty::Unknown,
        },
        "read" | "write" | "try_read" | "try_write" => match held_by(receiver, "RwLock") {
            Some(held) => Ty::external("Result", vec![Ty::external("RwLockReadGuard", vec![held])]),
            None => Ty::Unknown,
        },
        "borrow" | "borrow_mut" | "try_borrow" | "try_borrow_mut" => {
            match held_by(receiver, "RefCell") {
                Some(held) => Ty::external("Ref", vec![held]),
                None => same(),
            }
        }
        "get_mut" | "get" if matches!(base_name, "Mutex" | "RwLock" | "RefCell" | "Cell") => {
            payload(base)
        }
        "get" | "get_mut" | "remove" | "swap_remove" | "insert" if is_map => Ty::external(
            "Option",
            vec![base_args.get(1).cloned().unwrap_or(Ty::Unknown)],
        ),
        "values" | "values_mut" | "into_values" if is_map => Ty::external(
            "Vec",
            vec![base_args.get(1).cloned().unwrap_or(Ty::Unknown)],
        ),
        "keys" | "into_keys" if is_map => Ty::external(
            "Vec",
            vec![base_args.first().cloned().unwrap_or(Ty::Unknown)],
        ),
        "ok" if base_name == "Result" => Ty::external(
            "Option",
            vec![base_args.first().cloned().unwrap_or(Ty::Unknown)],
        ),
        "ok_or" | "ok_or_else" if base_name == "Option" => Ty::external(
            "Result",
            vec![base_args.first().cloned().unwrap_or(Ty::Unknown)],
        ),
        // Same value, possibly borrowed, adapted or re-wrapped.
        "clone" | "to_owned" | "as_ref" | "as_mut" | "deref" | "deref_mut" | "by_ref"
        | "as_deref" | "as_deref_mut" | "take" | "cloned" | "copied" | "rev" | "skip"
        | "step_by" | "peekable" | "filter" | "inspect" | "take_while" | "skip_while" | "chain"
        | "cycle" | "fuse" | "iter" | "iter_mut" | "into_iter" | "drain" | "as_slice"
        | "as_mut_slice" | "to_vec" | "into_boxed_slice" | "map_err" | "or" | "or_else"
        | "context" | "with_context" | "into_owned" | "to_mut" | "get_ref" | "as_pin_mut"
        | "as_pin_ref" | "into_vec" | "replace" | "split_off" | "peek_mut" | "into_boxed"
        | "sorted" | "unwrap_or_clone" | "into_sorted_vec" | "lines" | "split" => match name {
            "lines" | "split" if !matches!(base_name, "Vec" | "VecDeque") => {
                Ty::external("Vec", vec![Ty::external("str", Vec::new())])
            }
            _ => same(),
        },
        // One element, maybe.
        "first" | "last" | "get" | "pop" | "next" | "peek" | "next_back" | "find" | "max"
        | "min" | "nth" | "first_mut" | "last_mut" | "pop_front" | "pop_back" | "front"
        | "back" | "front_mut" | "back_mut" | "max_by_key" | "min_by_key" | "max_by" | "min_by"
        | "reduce" | "get_mut" | "next_if" => option_of_payload(),
        "remove" | "swap_remove" => payload(receiver),
        "enumerate" => Ty::external("Enumerate", vec![same()]),
        "to_string" | "to_lowercase" | "to_uppercase" | "to_string_lossy" => {
            Ty::external("String", Vec::new())
        }
        "chars" | "bytes" | "split_whitespace" | "trim" | "as_str" | "as_bytes" | "trim_end"
        | "trim_start" => Ty::external("str", Vec::new()),
        _ => Ty::Unknown,
    }
}
