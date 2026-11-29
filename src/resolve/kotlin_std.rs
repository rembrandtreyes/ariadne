//! What the Kotlin resolver knows about the standard library and the JDK.
//!
//! Enough to tell overloads apart by the types of their arguments (`String`
//! is not a `Set`, a `Class` is a `Type`), to type the values common
//! library calls give (`listOf(a)`, `x.toString()`), and to know which
//! lambdas have a receiver (`apply`, `with`, `buildList`).
//!
//! A type missing from these tables is simply not known: the resolver then
//! answers "maybe", never "no".

/// The qualified name of a type every Kotlin file sees without an import.
pub fn default_import(name: &str) -> Option<&'static str> {
    Some(match name {
        "Any" => "kotlin.Any",
        "Unit" => "kotlin.Unit",
        "Nothing" => "kotlin.Nothing",
        "String" => "kotlin.String",
        "Int" => "kotlin.Int",
        "Long" => "kotlin.Long",
        "Short" => "kotlin.Short",
        "Byte" => "kotlin.Byte",
        "Double" => "kotlin.Double",
        "Float" => "kotlin.Float",
        "Boolean" => "kotlin.Boolean",
        "Char" => "kotlin.Char",
        "Number" => "kotlin.Number",
        "UInt" => "kotlin.UInt",
        "ULong" => "kotlin.ULong",
        "UByte" => "kotlin.UByte",
        "UShort" => "kotlin.UShort",
        "Array" => "kotlin.Array",
        "IntArray" => "kotlin.IntArray",
        "LongArray" => "kotlin.LongArray",
        "ByteArray" => "kotlin.ByteArray",
        "CharArray" => "kotlin.CharArray",
        "ShortArray" => "kotlin.ShortArray",
        "DoubleArray" => "kotlin.DoubleArray",
        "FloatArray" => "kotlin.FloatArray",
        "BooleanArray" => "kotlin.BooleanArray",
        "CharSequence" => "kotlin.CharSequence",
        "Comparable" => "kotlin.Comparable",
        "Throwable" => "kotlin.Throwable",
        "Enum" => "kotlin.Enum",
        "Annotation" => "kotlin.Annotation",
        "Pair" => "kotlin.Pair",
        "Triple" => "kotlin.Triple",
        "Lazy" => "kotlin.Lazy",
        "Function" => "kotlin.Function",
        "Result" => "kotlin.Result",
        "Comparator" => "kotlin.Comparator",
        "List" => "kotlin.collections.List",
        "MutableList" => "kotlin.collections.MutableList",
        "Set" => "kotlin.collections.Set",
        "MutableSet" => "kotlin.collections.MutableSet",
        "Map" => "kotlin.collections.Map",
        "MutableMap" => "kotlin.collections.MutableMap",
        "Collection" => "kotlin.collections.Collection",
        "MutableCollection" => "kotlin.collections.MutableCollection",
        "Iterable" => "kotlin.collections.Iterable",
        "MutableIterable" => "kotlin.collections.MutableIterable",
        "Iterator" => "kotlin.collections.Iterator",
        "MutableIterator" => "kotlin.collections.MutableIterator",
        "ListIterator" => "kotlin.collections.ListIterator",
        "ArrayList" => "kotlin.collections.ArrayList",
        "HashMap" => "kotlin.collections.HashMap",
        "HashSet" => "kotlin.collections.HashSet",
        "LinkedHashMap" => "kotlin.collections.LinkedHashMap",
        "LinkedHashSet" => "kotlin.collections.LinkedHashSet",
        "ArrayDeque" => "kotlin.collections.ArrayDeque",
        "Sequence" => "kotlin.sequences.Sequence",
        "StringBuilder" => "kotlin.text.StringBuilder",
        "Appendable" => "kotlin.text.Appendable",
        "Regex" => "kotlin.text.Regex",
        "IntRange" => "kotlin.ranges.IntRange",
        "LongRange" => "kotlin.ranges.LongRange",
        "CharRange" => "kotlin.ranges.CharRange",
        "Exception" => "kotlin.Exception",
        "RuntimeException" => "kotlin.RuntimeException",
        "Error" => "kotlin.Error",
        "IllegalArgumentException" => "kotlin.IllegalArgumentException",
        "IllegalStateException" => "kotlin.IllegalStateException",
        "IndexOutOfBoundsException" => "kotlin.IndexOutOfBoundsException",
        "UnsupportedOperationException" => "kotlin.UnsupportedOperationException",
        "NumberFormatException" => "kotlin.NumberFormatException",
        "NullPointerException" => "kotlin.NullPointerException",
        "ClassCastException" => "kotlin.ClassCastException",
        "ArithmeticException" => "kotlin.ArithmeticException",
        "AssertionError" => "kotlin.AssertionError",
        "NoSuchElementException" => "kotlin.NoSuchElementException",
        "ConcurrentModificationException" => "kotlin.ConcurrentModificationException",
        "Class" => "java.lang.Class",
        "Object" => "kotlin.Any",
        "Thread" => "java.lang.Thread",
        "ThreadLocal" => "java.lang.ThreadLocal",
        "Runnable" => "java.lang.Runnable",
        "System" => "java.lang.System",
        "Math" => "java.lang.Math",
        "Integer" => "kotlin.Int",
        "Character" => "kotlin.Char",
        "Void" => "java.lang.Void",
        "ClassLoader" => "java.lang.ClassLoader",
        "AutoCloseable" => "java.lang.AutoCloseable",
        "Cloneable" => "java.lang.Cloneable",
        "StringBuffer" => "java.lang.StringBuffer",
        "StackTraceElement" => "java.lang.StackTraceElement",
        "InterruptedException" => "java.lang.InterruptedException",
        "ClassNotFoundException" => "java.lang.ClassNotFoundException",
        "NoSuchMethodException" => "java.lang.NoSuchMethodException",
        "NoSuchFieldException" => "java.lang.NoSuchFieldException",
        "IllegalAccessException" => "java.lang.IllegalAccessException",
        "InstantiationException" => "java.lang.InstantiationException",
        "ReflectiveOperationException" => "java.lang.ReflectiveOperationException",
        "SecurityException" => "java.lang.SecurityException",
        "StackOverflowError" => "java.lang.StackOverflowError",
        "OutOfMemoryError" => "java.lang.OutOfMemoryError",
        "CloneNotSupportedException" => "java.lang.CloneNotSupportedException",
        _ => return None,
    })
}

/// One spelling for types the JDK and Kotlin both name, and for the
/// read-only and mutable views of a collection, which share an object.
pub fn canonical(qualified: &str) -> &str {
    match qualified {
        "java.lang.String" => "kotlin.String",
        "java.lang.Object" => "kotlin.Any",
        "java.lang.Integer" => "kotlin.Int",
        "java.lang.Long" => "kotlin.Long",
        "java.lang.Short" => "kotlin.Short",
        "java.lang.Byte" => "kotlin.Byte",
        "java.lang.Double" => "kotlin.Double",
        "java.lang.Float" => "kotlin.Float",
        "java.lang.Boolean" => "kotlin.Boolean",
        "java.lang.Character" => "kotlin.Char",
        "java.lang.Number" => "kotlin.Number",
        "java.lang.CharSequence" => "kotlin.CharSequence",
        "java.lang.Comparable" => "kotlin.Comparable",
        "java.lang.Throwable" => "kotlin.Throwable",
        "java.lang.Enum" => "kotlin.Enum",
        "java.lang.annotation.Annotation" => "kotlin.Annotation",
        "java.lang.Iterable"
        | "kotlin.collections.MutableIterable"
        | "kotlin.collections.Iterable" => "kotlin.collections.Iterable",
        "java.util.Iterator"
        | "kotlin.collections.MutableIterator"
        | "kotlin.collections.Iterator" => "kotlin.collections.Iterator",
        "java.util.Collection"
        | "kotlin.collections.MutableCollection"
        | "kotlin.collections.Collection" => "kotlin.collections.Collection",
        "java.util.List" | "kotlin.collections.MutableList" | "kotlin.collections.List" => {
            "kotlin.collections.List"
        }
        "java.util.Set" | "kotlin.collections.MutableSet" | "kotlin.collections.Set" => {
            "kotlin.collections.Set"
        }
        "java.util.Map" | "kotlin.collections.MutableMap" | "kotlin.collections.Map" => {
            "kotlin.collections.Map"
        }
        "java.util.Map.Entry"
        | "kotlin.collections.MutableMap.MutableEntry"
        | "kotlin.collections.Map.Entry" => "kotlin.collections.Map.Entry",
        "java.util.ArrayList" => "kotlin.collections.ArrayList",
        "java.util.HashMap" => "kotlin.collections.HashMap",
        "java.util.HashSet" => "kotlin.collections.HashSet",
        "java.util.LinkedHashMap" => "kotlin.collections.LinkedHashMap",
        "java.util.LinkedHashSet" => "kotlin.collections.LinkedHashSet",
        "java.lang.StringBuilder" => "kotlin.text.StringBuilder",
        "java.lang.Appendable" => "kotlin.text.Appendable",
        "java.util.Comparator" => "kotlin.Comparator",
        "java.lang.Exception" => "kotlin.Exception",
        "java.lang.RuntimeException" => "kotlin.RuntimeException",
        "java.lang.Error" => "kotlin.Error",
        "java.lang.IllegalArgumentException" => "kotlin.IllegalArgumentException",
        "java.lang.IllegalStateException" => "kotlin.IllegalStateException",
        "java.lang.IndexOutOfBoundsException" => "kotlin.IndexOutOfBoundsException",
        "java.lang.UnsupportedOperationException" => "kotlin.UnsupportedOperationException",
        "java.lang.NumberFormatException" => "kotlin.NumberFormatException",
        "java.lang.NullPointerException" => "kotlin.NullPointerException",
        "java.lang.ClassCastException" => "kotlin.ClassCastException",
        "java.lang.ArithmeticException" => "kotlin.ArithmeticException",
        "java.lang.AssertionError" => "kotlin.AssertionError",
        "java.util.NoSuchElementException" => "kotlin.NoSuchElementException",
        "java.util.ConcurrentModificationException" => "kotlin.ConcurrentModificationException",
        other => other,
    }
}

const SERIALIZABLE: &str = "java.io.Serializable";
const COMPARABLE: &str = "kotlin.Comparable";
const ITERABLE: &str = "kotlin.collections.Iterable";
const COLLECTION: &str = "kotlin.collections.Collection";
const THROWABLE: &str = "kotlin.Throwable";
const EXCEPTION: &str = "kotlin.Exception";
const RUNTIME: &str = "kotlin.RuntimeException";

/// Every supertype of a known type, `kotlin.Any` aside. `None` for a type
/// these tables do not describe. Names are canonical.
pub fn supertypes(qualified: &str) -> Option<&'static [&'static str]> {
    Some(match qualified {
        "kotlin.Any" | "kotlin.Unit" | "kotlin.Nothing" => &[],
        "kotlin.String" => &["kotlin.CharSequence", COMPARABLE, SERIALIZABLE],
        "kotlin.Int" | "kotlin.Long" | "kotlin.Short" | "kotlin.Byte" | "kotlin.Double"
        | "kotlin.Float" => &["kotlin.Number", COMPARABLE, SERIALIZABLE],
        "kotlin.Boolean" | "kotlin.Char" => &[COMPARABLE, SERIALIZABLE],
        "kotlin.Number" => &[SERIALIZABLE],
        "kotlin.CharSequence" | "kotlin.Comparable" | "kotlin.Annotation" => &[],
        "kotlin.Array"
        | "kotlin.IntArray"
        | "kotlin.LongArray"
        | "kotlin.ByteArray"
        | "kotlin.CharArray"
        | "kotlin.ShortArray"
        | "kotlin.DoubleArray"
        | "kotlin.FloatArray"
        | "kotlin.BooleanArray" => &["java.lang.Cloneable", SERIALIZABLE],
        "kotlin.Pair" | "kotlin.Triple" => &[SERIALIZABLE],
        "kotlin.collections.Iterable" | "kotlin.collections.Iterator" => &[],
        "kotlin.collections.Collection" => &[ITERABLE],
        "kotlin.collections.List" | "kotlin.collections.Set" => &[COLLECTION, ITERABLE],
        "kotlin.collections.Map" | "kotlin.collections.Map.Entry" | "kotlin.sequences.Sequence" => {
            &[]
        }
        "kotlin.collections.ArrayList" => &[
            "kotlin.collections.List",
            COLLECTION,
            ITERABLE,
            "java.util.AbstractList",
            "java.util.AbstractCollection",
            "java.util.RandomAccess",
            "java.lang.Cloneable",
            SERIALIZABLE,
        ],
        "kotlin.collections.HashSet" => &[
            "kotlin.collections.Set",
            COLLECTION,
            ITERABLE,
            "java.util.AbstractSet",
            "java.util.AbstractCollection",
            "java.lang.Cloneable",
            SERIALIZABLE,
        ],
        "kotlin.collections.LinkedHashSet" => &[
            "kotlin.collections.HashSet",
            "kotlin.collections.Set",
            COLLECTION,
            ITERABLE,
            "java.util.AbstractSet",
            "java.util.AbstractCollection",
            "java.util.SequencedSet",
            "java.util.SequencedCollection",
            "java.lang.Cloneable",
            SERIALIZABLE,
        ],
        "kotlin.collections.HashMap" => &[
            "kotlin.collections.Map",
            "java.util.AbstractMap",
            "java.lang.Cloneable",
            SERIALIZABLE,
        ],
        "kotlin.collections.LinkedHashMap" => &[
            "kotlin.collections.HashMap",
            "kotlin.collections.Map",
            "java.util.AbstractMap",
            "java.util.SequencedMap",
            "java.lang.Cloneable",
            SERIALIZABLE,
        ],
        "kotlin.text.StringBuilder" => &[
            "kotlin.CharSequence",
            "kotlin.text.Appendable",
            "java.lang.AbstractStringBuilder",
            COMPARABLE,
            SERIALIZABLE,
        ],
        "kotlin.text.Regex" => &[SERIALIZABLE],
        "kotlin.ranges.IntRange" | "kotlin.ranges.LongRange" | "kotlin.ranges.CharRange" => &[
            ITERABLE,
            "kotlin.ranges.ClosedRange",
            "kotlin.ranges.OpenEndRange",
            SERIALIZABLE,
        ],
        "kotlin.Throwable" => &[SERIALIZABLE],
        "kotlin.Exception" | "kotlin.Error" => &[THROWABLE, SERIALIZABLE],
        "kotlin.RuntimeException"
        | "java.io.IOException"
        | "java.lang.ReflectiveOperationException"
        | "java.lang.InterruptedException"
        | "java.lang.CloneNotSupportedException" => &[EXCEPTION, THROWABLE, SERIALIZABLE],
        "kotlin.IllegalArgumentException"
        | "kotlin.IllegalStateException"
        | "kotlin.IndexOutOfBoundsException"
        | "kotlin.UnsupportedOperationException"
        | "kotlin.NullPointerException"
        | "kotlin.ClassCastException"
        | "kotlin.ArithmeticException"
        | "kotlin.NoSuchElementException"
        | "kotlin.ConcurrentModificationException"
        | "java.lang.SecurityException" => &[RUNTIME, EXCEPTION, THROWABLE, SERIALIZABLE],
        "kotlin.NumberFormatException" => &[
            "kotlin.IllegalArgumentException",
            RUNTIME,
            EXCEPTION,
            THROWABLE,
            SERIALIZABLE,
        ],
        "java.lang.ClassNotFoundException"
        | "java.lang.NoSuchMethodException"
        | "java.lang.NoSuchFieldException"
        | "java.lang.IllegalAccessException"
        | "java.lang.InstantiationException"
        | "java.lang.reflect.InvocationTargetException" => &[
            "java.lang.ReflectiveOperationException",
            EXCEPTION,
            THROWABLE,
            SERIALIZABLE,
        ],
        "java.io.EOFException" | "java.io.FileNotFoundException" => {
            &["java.io.IOException", EXCEPTION, THROWABLE, SERIALIZABLE]
        }
        "kotlin.AssertionError" | "java.lang.StackOverflowError" | "java.lang.OutOfMemoryError" => {
            &["kotlin.Error", THROWABLE, SERIALIZABLE]
        }
        "java.lang.Class" => &[
            "java.lang.reflect.Type",
            "java.lang.reflect.AnnotatedElement",
            "java.lang.reflect.GenericDeclaration",
            "java.lang.invoke.TypeDescriptor",
            "java.lang.invoke.TypeDescriptor.OfField",
            "java.lang.constant.Constable",
            SERIALIZABLE,
        ],
        "java.lang.reflect.Type" | "java.lang.reflect.AnnotatedElement" => &[],
        "java.lang.AutoCloseable" | "java.lang.Runnable" | "java.lang.Cloneable" => &[],
        "java.io.Closeable" => &["java.lang.AutoCloseable"],
        "java.io.Flushable" | "java.io.Serializable" => &[],
        "java.lang.reflect.GenericDeclaration" => &["java.lang.reflect.AnnotatedElement"],
        "java.lang.reflect.ParameterizedType"
        | "java.lang.reflect.GenericArrayType"
        | "java.lang.reflect.WildcardType" => &["java.lang.reflect.Type"],
        "java.lang.reflect.TypeVariable" => &[
            "java.lang.reflect.Type",
            "java.lang.reflect.AnnotatedElement",
        ],
        "java.lang.reflect.AccessibleObject" => &["java.lang.reflect.AnnotatedElement"],
        "java.lang.reflect.Field" => &[
            "java.lang.reflect.AccessibleObject",
            "java.lang.reflect.AnnotatedElement",
            "java.lang.reflect.Member",
        ],
        "java.lang.reflect.Method" | "java.lang.reflect.Constructor" => &[
            "java.lang.reflect.Executable",
            "java.lang.reflect.AccessibleObject",
            "java.lang.reflect.AnnotatedElement",
            "java.lang.reflect.GenericDeclaration",
            "java.lang.reflect.Member",
        ],
        "kotlin.reflect.KType" => &["kotlin.reflect.KAnnotatedElement"],
        "kotlin.reflect.KClass" => &[
            "kotlin.reflect.KDeclarationContainer",
            "kotlin.reflect.KAnnotatedElement",
            "kotlin.reflect.KClassifier",
        ],
        "kotlin.reflect.KTypeParameter" => &["kotlin.reflect.KClassifier"],
        "java.math.BigDecimal" | "java.math.BigInteger" => {
            &["kotlin.Number", COMPARABLE, SERIALIZABLE]
        }
        _ => return None,
    })
}

/// A class nothing can extend.
pub fn is_final(qualified: &str) -> bool {
    matches!(
        qualified,
        "kotlin.String"
            | "kotlin.Int"
            | "kotlin.Long"
            | "kotlin.Short"
            | "kotlin.Byte"
            | "kotlin.Double"
            | "kotlin.Float"
            | "kotlin.Boolean"
            | "kotlin.Char"
            | "kotlin.Unit"
            | "kotlin.Array"
            | "kotlin.IntArray"
            | "kotlin.LongArray"
            | "kotlin.ByteArray"
            | "kotlin.CharArray"
            | "kotlin.ShortArray"
            | "kotlin.DoubleArray"
            | "kotlin.FloatArray"
            | "kotlin.BooleanArray"
            | "kotlin.Pair"
            | "kotlin.Triple"
            | "kotlin.text.StringBuilder"
            | "kotlin.text.Regex"
            | "java.lang.Class"
            | "java.lang.reflect.Field"
            | "java.lang.reflect.Method"
            | "java.lang.reflect.Constructor"
    )
}

/// Is a type of these tables an interface a lambda can stand for, or a
/// supertype of every function?
pub fn accepts_lambda(qualified: &str) -> Option<bool> {
    match qualified {
        "kotlin.Any" | "kotlin.Function" | "java.lang.Runnable" | "kotlin.Comparator" => Some(true),
        other if supertypes(other).is_some() => Some(false),
        _ => None,
    }
}

/// Types an integer literal can be.
pub fn accepts_integer_literal(qualified: &str) -> Option<bool> {
    match qualified {
        "kotlin.Int"
        | "kotlin.Long"
        | "kotlin.Short"
        | "kotlin.Byte"
        | "kotlin.Number"
        | "kotlin.Any"
        | "kotlin.Comparable"
        | "java.io.Serializable" => Some(true),
        other if supertypes(other).is_some() => Some(false),
        _ => None,
    }
}

/// What iterating a value of this type yields: the index of the type
/// argument that is the element. `None` for a type that is not a known
/// collection.
pub fn element_argument(qualified: &str) -> Option<usize> {
    match qualified {
        "kotlin.Array"
        | "kotlin.collections.Iterable"
        | "kotlin.collections.Iterator"
        | "kotlin.collections.ListIterator"
        | "kotlin.collections.Collection"
        | "kotlin.collections.List"
        | "kotlin.collections.Set"
        | "kotlin.collections.ArrayList"
        | "kotlin.collections.HashSet"
        | "kotlin.collections.LinkedHashSet"
        | "kotlin.collections.ArrayDeque"
        | "kotlin.sequences.Sequence" => Some(0),
        _ => None,
    }
}

/// Is `name` a member the library declares in this type itself? A member
/// is called before any extension of the same name, the repository's
/// included.
pub fn declares(qualified: &str, name: &str) -> bool {
    const COLLECTION: &[&str] = &["size", "contains", "containsAll", "isEmpty", "iterator"];
    const MUTABLE: &[&str] = &["add", "addAll", "remove", "removeAll", "retainAll", "clear"];
    const LIST: &[&str] = &[
        "get",
        "set",
        "indexOf",
        "lastIndexOf",
        "listIterator",
        "subList",
        "removeAt",
    ];
    const MAP: &[&str] = &[
        "get",
        "put",
        "putAll",
        "remove",
        "clear",
        "containsKey",
        "containsValue",
        "isEmpty",
        "size",
        "keys",
        "values",
        "entries",
    ];
    const TEXT: &[&str] = &["get", "length", "subSequence"];
    let own: &[&[&str]] = match canonical(qualified) {
        "kotlin.collections.List" | "kotlin.collections.ArrayList" => &[COLLECTION, MUTABLE, LIST],
        "kotlin.collections.Set"
        | "kotlin.collections.HashSet"
        | "kotlin.collections.LinkedHashSet"
        | "kotlin.collections.Collection" => &[COLLECTION, MUTABLE],
        "kotlin.collections.Map"
        | "kotlin.collections.HashMap"
        | "kotlin.collections.LinkedHashMap" => &[MAP],
        "kotlin.String" | "kotlin.CharSequence" | "kotlin.text.StringBuilder" => &[TEXT],
        "kotlin.Array" => &[&["get", "set", "size", "iterator"]],
        _ => &[],
    };
    matches!(name, "toString" | "equals" | "hashCode")
        || own.iter().any(|names| names.contains(&name))
}

/// Does a value with a narrower type argument at `index` fit where this
/// type is asked for (`List<Cat>` where `List<Animal>` is)? True for the
/// arguments the library declares `out`.
pub fn covariant(qualified: &str, index: usize) -> bool {
    match qualified {
        "kotlin.collections.Iterable"
        | "kotlin.collections.Iterator"
        | "kotlin.collections.Collection"
        | "kotlin.collections.List"
        | "kotlin.collections.Set"
        | "kotlin.sequences.Sequence"
        | "kotlin.Lazy"
        | "kotlin.Pair"
        | "kotlin.Triple"
        | "kotlin.collections.Map.Entry" => true,
        "kotlin.collections.Map" => index == 1,
        _ => false,
    }
}

pub fn is_map(qualified: &str) -> bool {
    matches!(
        qualified,
        "kotlin.collections.Map"
            | "kotlin.collections.HashMap"
            | "kotlin.collections.LinkedHashMap"
    )
}

/// The type a library function of this name constructs, whatever its
/// arguments: `(qualified type, element comes from the arguments)`.
pub fn factory(name: &str) -> Option<(&'static str, bool)> {
    Some(match name {
        "listOf" | "mutableListOf" | "arrayListOf" | "listOfNotNull" => {
            ("kotlin.collections.List", true)
        }
        "emptyList" | "buildList" => ("kotlin.collections.List", false),
        "setOf" | "mutableSetOf" | "hashSetOf" | "linkedSetOf" | "setOfNotNull" => {
            ("kotlin.collections.Set", true)
        }
        "emptySet" | "buildSet" => ("kotlin.collections.Set", false),
        "mapOf" | "mutableMapOf" | "hashMapOf" | "linkedMapOf" | "emptyMap" | "buildMap" => {
            ("kotlin.collections.Map", false)
        }
        "arrayOf" => ("kotlin.Array", true),
        "arrayOfNulls" | "emptyArray" => ("kotlin.Array", false),
        "sequenceOf" => ("kotlin.sequences.Sequence", true),
        "emptySequence" | "sequence" | "generateSequence" => ("kotlin.sequences.Sequence", false),
        "buildString" => ("kotlin.String", false),
        "typeOf" => ("kotlin.reflect.KType", false),
        "intArrayOf" => ("kotlin.IntArray", false),
        "longArrayOf" => ("kotlin.LongArray", false),
        "byteArrayOf" => ("kotlin.ByteArray", false),
        "charArrayOf" => ("kotlin.CharArray", false),
        "booleanArrayOf" => ("kotlin.BooleanArray", false),
        "doubleArrayOf" => ("kotlin.DoubleArray", false),
        "floatArrayOf" => ("kotlin.FloatArray", false),
        _ => return None,
    })
}

/// The type a library method of this name returns on any receiver.
pub fn method_result(name: &str) -> Option<&'static str> {
    Some(match name {
        "toString"
        | "trim"
        | "trimIndent"
        | "trimMargin"
        | "substring"
        | "lowercase"
        | "uppercase"
        | "joinToString"
        | "replace"
        | "format"
        | "repeat"
        | "padStart"
        | "padEnd"
        | "removePrefix"
        | "removeSuffix"
        | "substringBefore"
        | "substringAfter"
        | "substringBeforeLast"
        | "substringAfterLast"
        | "trimEnd"
        | "trimStart" => "kotlin.String",
        "toInt" | "hashCode" | "compareTo" | "indexOf" | "lastIndexOf" | "count" => "kotlin.Int",
        "toLong" => "kotlin.Long",
        "toDouble" => "kotlin.Double",
        "toFloat" => "kotlin.Float",
        "toShort" => "kotlin.Short",
        "toByte" => "kotlin.Byte",
        "toChar" => "kotlin.Char",
        "equals" | "isEmpty" | "isNotEmpty" | "isBlank" | "isNotBlank" | "contains"
        | "containsKey" | "containsValue" | "startsWith" | "endsWith" | "any" | "all" | "none"
        | "hasNext" | "isNullOrEmpty" | "isNullOrBlank" | "isInstance" | "isAssignableFrom" => {
            "kotlin.Boolean"
        }
        "toBigDecimal" => "java.math.BigDecimal",
        "toBigInteger" => "java.math.BigInteger",
        "toRegex" => "kotlin.text.Regex",
        "toCharArray" => "kotlin.CharArray",
        "toByteArray" | "encodeToByteArray" => "kotlin.ByteArray",
        _ => return None,
    })
}

/// What a member of a library type gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gives {
    /// A value of this type.
    Type(&'static str),
    /// A value of the receiver's type argument at this index.
    Argument(usize),
    /// A value of this type with the receiver's type arguments.
    Same(&'static str),
}

/// The type of a property of a library type, where it is known.
pub fn property_of(qualified: &str, name: &str) -> Option<Gives> {
    Some(match (canonical(qualified), name) {
        ("kotlin.reflect.KClass", "java" | "javaObjectType" | "javaPrimitiveType") => {
            Gives::Same("java.lang.Class")
        }
        ("java.lang.Class", "kotlin") => Gives::Same("kotlin.reflect.KClass"),
        ("java.lang.Class", "name" | "simpleName" | "canonicalName" | "typeName") => {
            Gives::Type("kotlin.String")
        }
        ("kotlin.collections.Map.Entry" | "kotlin.Pair" | "kotlin.Triple", "key" | "first") => {
            Gives::Argument(0)
        }
        ("kotlin.collections.Map.Entry" | "kotlin.Pair" | "kotlin.Triple", "value" | "second") => {
            Gives::Argument(1)
        }
        ("kotlin.Triple", "third") => Gives::Argument(2),
        ("kotlin.Lazy", "value") => Gives::Argument(0),
        ("kotlin.String" | "kotlin.CharSequence" | "kotlin.text.StringBuilder", "length") => {
            Gives::Type("kotlin.Int")
        }
        (collection, "size")
            if element_argument(collection).is_some()
                || is_map(collection)
                || collection.ends_with("Array") =>
        {
            Gives::Type("kotlin.Int")
        }
        _ => return None,
    })
}

/// The type a method of a library type returns, where it is known.
pub fn method_of(qualified: &str, name: &str) -> Option<Gives> {
    Some(match (canonical(qualified), name) {
        (
            "java.lang.ThreadLocal"
            | "java.util.concurrent.atomic.AtomicReference"
            | "java.lang.ref.Reference"
            | "java.lang.ref.WeakReference"
            | "java.lang.ref.SoftReference"
            | "java.util.Optional"
            | "java.util.concurrent.Future"
            | "java.util.function.Supplier",
            "get",
        ) => Gives::Argument(0),
        _ => return None,
    })
}

/// How a library function treats a lambda passed to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LambdaUse {
    /// `x.apply { … }`, `x.run { … }`: the value before the dot is `this`.
    ReceiverIsThis,
    /// `with(x) { … }`: the first argument is `this`.
    FirstArgumentIsThis,
    /// `buildList { … }`: `this` is a value of this library type.
    ThisIs(&'static str),
    /// `x.let { … }`, `x.also { … }`: the value before the dot is `it`.
    ReceiverIsParameter,
    /// `xs.forEach { … }`: an element of the value before the dot is `it`.
    ElementIsParameter,
    /// `xs.forEachIndexed { i, x -> … }`.
    IndexThenElement,
    /// No receiver, and nothing known about the parameters.
    Plain,
}

/// The lambda convention of a library function, by its name and whether it
/// is called on a value. `None` when the name is not a known one.
pub fn lambda_use(name: &str, on_value: bool) -> Option<LambdaUse> {
    Some(match (name, on_value) {
        ("apply" | "run", true) => LambdaUse::ReceiverIsThis,
        ("with", false) => LambdaUse::FirstArgumentIsThis,
        ("buildString", false) => LambdaUse::ThisIs("kotlin.text.StringBuilder"),
        ("buildList", false) => LambdaUse::ThisIs("kotlin.collections.List"),
        ("buildSet", false) => LambdaUse::ThisIs("kotlin.collections.Set"),
        ("buildMap", false) => LambdaUse::ThisIs("kotlin.collections.Map"),
        ("sequence" | "iterator", false) => LambdaUse::ThisIs("kotlin.sequences.SequenceScope"),
        ("let" | "also" | "takeIf" | "takeUnless" | "use", true) => LambdaUse::ReceiverIsParameter,
        (
            "forEach" | "map" | "mapNotNull" | "filter" | "filterNot" | "any" | "all" | "none"
            | "first" | "firstOrNull" | "last" | "lastOrNull" | "find" | "findLast" | "single"
            | "singleOrNull" | "count" | "flatMap" | "sortedBy" | "sortedByDescending"
            | "maxByOrNull" | "minByOrNull" | "maxOf" | "minOf" | "sumOf" | "associateBy"
            | "associateWith" | "associate" | "groupBy" | "partition" | "onEach" | "indexOfFirst"
            | "indexOfLast" | "takeWhile" | "dropWhile" | "distinctBy" | "mapTo" | "filterTo"
            | "removeAll" | "retainAll" | "removeIf" | "joinToString",
            true,
        ) => LambdaUse::ElementIsParameter,
        ("forEachIndexed" | "mapIndexed" | "filterIndexed" | "mapIndexedNotNull", true) => {
            LambdaUse::IndexThenElement
        }
        (
            "run" | "synchronized" | "lazy" | "repeat" | "require" | "check" | "requireNotNull"
            | "checkNotNull" | "assert" | "error" | "thread" | "runCatching" | "measureTimeMillis"
            | "measureNanoTime" | "lazyOf" | "compareBy" | "Comparator" | "Runnable" | "Thread",
            false,
        ) => LambdaUse::Plain,
        (
            "getOrPut" | "getOrElse" | "computeIfAbsent" | "fold" | "reduce" | "sortedWith"
            | "sortWith" | "onFailure" | "onSuccess" | "recover" | "orElse" | "ifEmpty" | "ifBlank",
            true,
        ) => LambdaUse::Plain,
        _ => return None,
    })
}

/// Does a value of this library type have a member or a library extension
/// of this name? `None` when the type's members are not listed here.
pub fn has_member(qualified: &str, name: &str) -> Option<bool> {
    const ANY: &[&str] = &[
        "toString",
        "equals",
        "hashCode",
        "let",
        "also",
        "apply",
        "run",
        "takeIf",
        "takeUnless",
        "to",
        "javaClass",
    ];
    const COLLECTION: &[&str] = &[
        "add",
        "addAll",
        "remove",
        "removeAll",
        "retainAll",
        "clear",
        "contains",
        "containsAll",
        "isEmpty",
        "isNotEmpty",
        "iterator",
        "size",
        "forEach",
        "map",
        "filter",
        "any",
        "all",
        "none",
        "first",
        "firstOrNull",
        "last",
        "lastOrNull",
        "single",
        "count",
        "toList",
        "toSet",
        "toMutableList",
        "toMutableSet",
        "toTypedArray",
        "joinToString",
        "indices",
        "plus",
        "minus",
        "sorted",
        "sortedBy",
        "reversed",
        "asReversed",
        "find",
        "flatMap",
        "mapNotNull",
        "filterNot",
        "filterIsInstance",
        "distinct",
        "removeIf",
        "stream",
        "plusAssign",
        "minusAssign",
        "withIndex",
        "zip",
        "associate",
        "associateBy",
        "groupBy",
        "fold",
        "reduce",
        "sumOf",
        "maxOrNull",
        "minOrNull",
        "take",
        "drop",
        "chunked",
    ];
    const LIST: &[&str] = &[
        "get",
        "set",
        "indexOf",
        "lastIndexOf",
        "listIterator",
        "subList",
        "removeAt",
        "removeFirst",
        "removeLast",
        "getOrNull",
        "getOrElse",
        "lastIndex",
        "sort",
        "sortBy",
        "sortWith",
        "reverse",
        "shuffle",
        "fill",
        "elementAt",
        "component1",
        "component2",
    ];
    const MAP: &[&str] = &[
        "put",
        "putAll",
        "get",
        "getValue",
        "getOrPut",
        "getOrElse",
        "getOrDefault",
        "remove",
        "clear",
        "containsKey",
        "containsValue",
        "isEmpty",
        "isNotEmpty",
        "size",
        "keys",
        "values",
        "entries",
        "forEach",
        "map",
        "filter",
        "any",
        "all",
        "none",
        "set",
        "plus",
        "minus",
        "toMap",
        "toMutableMap",
        "toList",
        "iterator",
        "count",
        "mapValues",
        "mapKeys",
        "filterKeys",
        "filterValues",
        "computeIfAbsent",
        "putIfAbsent",
        "plusAssign",
    ];
    const BUILDER: &[&str] = &[
        "append",
        "appendLine",
        "insert",
        "delete",
        "deleteCharAt",
        "replace",
        "reverse",
        "setLength",
        "length",
        "clear",
        "indexOf",
        "lastIndexOf",
        "substring",
        "get",
        "set",
        "isEmpty",
        "isNotEmpty",
        "isBlank",
        "isNotBlank",
        "trim",
        "startsWith",
        "endsWith",
        "contains",
        "setCharAt",
        "capacity",
        "ensureCapacity",
        "appendRange",
        "lines",
        "first",
        "last",
        "lastIndex",
        "indices",
        "subSequence",
        "removeRange",
        "count",
        "any",
        "all",
        "none",
        "forEach",
    ];
    const SCOPE: &[&str] = &["yield", "yieldAll"];
    let own: &[&[&str]] = match canonical(qualified) {
        "kotlin.collections.List" | "kotlin.collections.ArrayList" => &[COLLECTION, LIST],
        "kotlin.collections.Set"
        | "kotlin.collections.HashSet"
        | "kotlin.collections.LinkedHashSet"
        | "kotlin.collections.Collection" => &[COLLECTION],
        "kotlin.collections.Map"
        | "kotlin.collections.HashMap"
        | "kotlin.collections.LinkedHashMap" => &[MAP],
        "kotlin.text.StringBuilder" => &[BUILDER],
        "kotlin.sequences.SequenceScope" => &[SCOPE],
        _ => return None,
    };
    Some(ANY.contains(&name) || own.iter().any(|names| names.contains(&name)))
}
