//! What the resolver knows about Swift's standard library: which names are
//! its types, which protocols those types conform to, and what common
//! members give.
//!
//! This is knowledge of the standard library, not of any indexed repository.
//! It is used to follow a value through library calls (`items.first?.run()`)
//! and to find the members a repository adds to library types and protocols
//! (`extension Collection { … }` reaches an `Array`).

/// Concrete types of the standard library and Foundation. A repository
/// cannot add members to them except through an extension of the type or of
/// a protocol it conforms to.
const CONCRETE: &[&str] = &[
    "Int",
    "Int8",
    "Int16",
    "Int32",
    "Int64",
    "UInt",
    "UInt8",
    "UInt16",
    "UInt32",
    "UInt64",
    "Double",
    "Float",
    "Bool",
    "String",
    "Substring",
    "Character",
    "Array",
    "ArraySlice",
    "ContiguousArray",
    "Dictionary",
    "Set",
    "Optional",
    "Range",
    "ClosedRange",
    "Void",
    "Never",
    "EnumeratedSequence",
];

const INTEGER: &[&str] = &[
    "Int", "Int8", "Int16", "Int32", "Int64", "UInt", "UInt8", "UInt16", "UInt32", "UInt64",
];

/// Is this a concrete type of the standard library?
pub fn is_concrete(name: &str) -> bool {
    CONCRETE.contains(&name)
}

/// Types that hold elements in order: `Array<T>` and its slices.
pub fn is_array(name: &str) -> bool {
    matches!(name, "Array" | "ArraySlice" | "ContiguousArray")
}

pub fn is_string(name: &str) -> bool {
    matches!(name, "String" | "Substring")
}

/// Protocols of the standard library and Foundation that code names often.
const PROTOCOLS: &[&str] = &[
    "Sequence",
    "Collection",
    "BidirectionalCollection",
    "RandomAccessCollection",
    "MutableCollection",
    "RangeReplaceableCollection",
    "LazySequenceProtocol",
    "IteratorProtocol",
    "StringProtocol",
    "SetAlgebra",
    "OptionSet",
    "RangeExpression",
    "Equatable",
    "Hashable",
    "Comparable",
    "Identifiable",
    "CaseIterable",
    "RawRepresentable",
    "Strideable",
    "AdditiveArithmetic",
    "Numeric",
    "SignedNumeric",
    "BinaryInteger",
    "FixedWidthInteger",
    "SignedInteger",
    "UnsignedInteger",
    "FloatingPoint",
    "BinaryFloatingPoint",
    "Encodable",
    "Decodable",
    "Codable",
    "CodingKey",
    "Encoder",
    "Decoder",
    "Error",
    "LocalizedError",
    "CustomNSError",
    "Sendable",
    "CustomStringConvertible",
    "CustomDebugStringConvertible",
    "LosslessStringConvertible",
    "TextOutputStream",
    "TextOutputStreamable",
    "ExpressibleByArrayLiteral",
    "ExpressibleByDictionaryLiteral",
    "ExpressibleByStringLiteral",
    "ExpressibleByStringInterpolation",
    "ExpressibleByIntegerLiteral",
    "ExpressibleByFloatLiteral",
    "ExpressibleByBooleanLiteral",
    "ExpressibleByNilLiteral",
    "Any",
    "AnyObject",
];

/// Is this a protocol of the standard library?
pub fn is_protocol(name: &str) -> bool {
    PROTOCOLS.contains(&name)
}

/// For a type whose values convert to no other without being asked:
/// numbers, text, characters and booleans. Types of one family pass for
/// one another here (`String` and `Substring` are told apart by few
/// descriptions the resolver builds).
pub fn scalar_family(name: &str) -> Option<&'static str> {
    Some(match name {
        "String" | "Substring" => "String",
        "Character" => "Character",
        "Bool" => "Bool",
        "Double" => "Double",
        "Float" => "Float",
        name => INTEGER.iter().find(|i| **i == name)?,
    })
}

/// Protocols a standard-library type conforms to, directly or through
/// refinement. Conditional conformances are listed too: code that uses one
/// compiles only where it holds.
pub fn conformances(name: &str) -> &'static [&'static str] {
    match name {
        "Array" | "ArraySlice" | "ContiguousArray" => &[
            "RandomAccessCollection",
            "MutableCollection",
            "RangeReplaceableCollection",
            "BidirectionalCollection",
            "Collection",
            "Sequence",
            "ExpressibleByArrayLiteral",
            "Equatable",
            "Hashable",
            "CustomStringConvertible",
            "CustomDebugStringConvertible",
            "Encodable",
            "Decodable",
        ],
        "String" | "Substring" => &[
            "StringProtocol",
            "RangeReplaceableCollection",
            "BidirectionalCollection",
            "Collection",
            "Sequence",
            "Comparable",
            "Equatable",
            "Hashable",
            "TextOutputStream",
            "TextOutputStreamable",
            "LosslessStringConvertible",
            "CustomStringConvertible",
            "CustomDebugStringConvertible",
            "ExpressibleByStringLiteral",
            "ExpressibleByStringInterpolation",
            "Encodable",
            "Decodable",
        ],
        "Dictionary" => &[
            "Collection",
            "Sequence",
            "ExpressibleByDictionaryLiteral",
            "Equatable",
            "Hashable",
            "CustomStringConvertible",
            "CustomDebugStringConvertible",
            "Encodable",
            "Decodable",
        ],
        "Set" => &[
            "SetAlgebra",
            "Collection",
            "Sequence",
            "ExpressibleByArrayLiteral",
            "Equatable",
            "Hashable",
            "CustomStringConvertible",
            "CustomDebugStringConvertible",
            "Encodable",
            "Decodable",
        ],
        "Range" | "ClosedRange" => &[
            "RangeExpression",
            "RandomAccessCollection",
            "BidirectionalCollection",
            "Collection",
            "Sequence",
            "Equatable",
            "Hashable",
            "CustomStringConvertible",
        ],
        "EnumeratedSequence" => &["Sequence"],
        "Character" => &[
            "Comparable",
            "Equatable",
            "Hashable",
            "TextOutputStreamable",
            "LosslessStringConvertible",
            "CustomStringConvertible",
            "ExpressibleByStringLiteral",
        ],
        "Bool" => &[
            "Equatable",
            "Hashable",
            "LosslessStringConvertible",
            "CustomStringConvertible",
            "ExpressibleByBooleanLiteral",
            "Encodable",
            "Decodable",
        ],
        "Double" | "Float" => &[
            "BinaryFloatingPoint",
            "FloatingPoint",
            "SignedNumeric",
            "Numeric",
            "AdditiveArithmetic",
            "Strideable",
            "Comparable",
            "Equatable",
            "Hashable",
            "LosslessStringConvertible",
            "CustomStringConvertible",
            "ExpressibleByFloatLiteral",
            "ExpressibleByIntegerLiteral",
            "Encodable",
            "Decodable",
        ],
        name if INTEGER.contains(&name) => &[
            "FixedWidthInteger",
            "BinaryInteger",
            "SignedInteger",
            "UnsignedInteger",
            "SignedNumeric",
            "Numeric",
            "AdditiveArithmetic",
            "Strideable",
            "Comparable",
            "Equatable",
            "Hashable",
            "LosslessStringConvertible",
            "CustomStringConvertible",
            "ExpressibleByIntegerLiteral",
            "Encodable",
            "Decodable",
        ],
        _ => &[],
    }
}

/// Protocols a standard-library protocol refines, transitively.
pub fn refines(protocol: &str) -> &'static [&'static str] {
    match protocol {
        "Collection" | "LazySequenceProtocol" | "IteratorProtocol" => &["Sequence"],
        "BidirectionalCollection" | "MutableCollection" | "RangeReplaceableCollection" => {
            &["Collection", "Sequence"]
        }
        "RandomAccessCollection" => &["BidirectionalCollection", "Collection", "Sequence"],
        "StringProtocol" => &[
            "BidirectionalCollection",
            "Collection",
            "Sequence",
            "Comparable",
            "Equatable",
            "Hashable",
            "TextOutputStream",
            "TextOutputStreamable",
            "LosslessStringConvertible",
            "CustomStringConvertible",
            "ExpressibleByStringLiteral",
            "ExpressibleByStringInterpolation",
        ],
        "SetAlgebra" => &["Equatable", "ExpressibleByArrayLiteral"],
        "Hashable" | "Comparable" => &["Equatable"],
        "Strideable" => &["Comparable", "Equatable"],
        "Numeric" => &[
            "AdditiveArithmetic",
            "Equatable",
            "ExpressibleByIntegerLiteral",
        ],
        "SignedNumeric" => &["Numeric", "AdditiveArithmetic", "Equatable"],
        "BinaryInteger" => &[
            "Numeric",
            "AdditiveArithmetic",
            "Strideable",
            "Comparable",
            "Equatable",
            "Hashable",
            "CustomStringConvertible",
        ],
        "FixedWidthInteger" | "SignedInteger" | "UnsignedInteger" => &[
            "BinaryInteger",
            "Numeric",
            "AdditiveArithmetic",
            "Strideable",
            "Comparable",
            "Equatable",
            "Hashable",
            "CustomStringConvertible",
            "LosslessStringConvertible",
        ],
        "FloatingPoint" => &[
            "SignedNumeric",
            "Numeric",
            "AdditiveArithmetic",
            "Strideable",
            "Comparable",
            "Equatable",
            "Hashable",
        ],
        "BinaryFloatingPoint" => &[
            "FloatingPoint",
            "SignedNumeric",
            "Numeric",
            "AdditiveArithmetic",
            "Strideable",
            "Comparable",
            "Equatable",
            "Hashable",
        ],
        "CaseIterable" | "RawRepresentable" | "Identifiable" | "Error" => &[],
        "LocalizedError" | "CustomNSError" => &["Error"],
        "Codable" => &["Encodable", "Decodable"],
        _ => &[],
    }
}

/// Can a literal of this kind (`int`, `float`, `string`, `bool`) be a
/// value of a type of this scalar family?
pub fn literal_fits(kind: &str, family: &str) -> bool {
    match kind {
        "int" => family == "Double" || family == "Float" || INTEGER.contains(&family),
        "float" => family == "Double" || family == "Float",
        "string" => family == "String" || family == "Character",
        "bool" => family == "Bool",
        _ => true,
    }
}

/// What a member of a sequence gives, in terms of the sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gives {
    /// One element.
    Element,
    /// An element, or nil.
    OptionalElement,
    /// An array of the elements.
    Elements,
    /// Pairs of a position and an element.
    Enumerated,
    Int,
    Bool,
    String,
}

/// Members every sequence or collection of the standard library has.
pub fn sequence_member(name: &str) -> Option<Gives> {
    Some(match name {
        "first" | "last" | "min" | "max" | "randomElement" | "popLast" | "popFirst" => {
            Gives::OptionalElement
        }
        "removeFirst" | "removeLast" | "remove" => Gives::Element,
        "filter" | "sorted" | "reversed" | "shuffled" | "dropFirst" | "dropLast" | "prefix"
        | "suffix" | "drop" => Gives::Elements,
        "enumerated" => Gives::Enumerated,
        "count" | "underestimatedCount" | "startIndex" | "endIndex" | "capacity" => Gives::Int,
        "isEmpty" | "contains" | "allSatisfy" | "elementsEqual" | "starts" => Gives::Bool,
        "joined" => Gives::String,
        _ => return None,
    })
}

/// Methods of a sequence that take a closure over its elements: the
/// closure's first parameter is one element.
pub fn takes_element_closure(name: &str) -> bool {
    matches!(
        name,
        "map"
            | "flatMap"
            | "compactMap"
            | "filter"
            | "forEach"
            | "first"
            | "last"
            | "contains"
            | "allSatisfy"
            | "firstIndex"
            | "lastIndex"
            | "drop"
            | "prefix"
            | "removeAll"
            | "partition"
            | "min"
            | "max"
            | "sorted"
            | "sort"
            | "reduce"
            | "split"
            | "mapValues"
            | "compactMapValues"
    )
}

/// Members of `String` and `Substring` that give text again.
pub fn string_member(name: &str) -> Option<Gives> {
    Some(match name {
        "lowercased"
        | "uppercased"
        | "capitalized"
        | "description"
        | "debugDescription"
        | "trimmingCharacters"
        | "replacingOccurrences"
        | "padding"
        | "appending"
        | "appendingPathComponent"
        | "addingPercentEncoding" => Gives::String,
        "hasPrefix" | "hasSuffix" => Gives::Bool,
        _ => return None,
    })
}
