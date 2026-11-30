//! What the Java and C# resolver knows of the platform libraries.
//!
//! Only shapes that decide which repository method a call reaches are
//! here: which library types are subtypes of which, which are final, and
//! what the element-giving members of collections return, so that
//! `nodes.get(0).text()` reaches `text` on the element type. A type is
//! named by its simple name; a library type is only looked up here when
//! the repository defines no type of that name in scope.

/// Simple names of `java.lang`, visible in every Java file.
pub fn is_java_lang(name: &str) -> bool {
    matches!(
        name,
        "Object"
            | "String"
            | "StringBuilder"
            | "StringBuffer"
            | "CharSequence"
            | "Comparable"
            | "Iterable"
            | "Cloneable"
            | "AutoCloseable"
            | "Appendable"
            | "Readable"
            | "Runnable"
            | "Thread"
            | "ThreadLocal"
            | "Integer"
            | "Long"
            | "Short"
            | "Byte"
            | "Character"
            | "Boolean"
            | "Double"
            | "Float"
            | "Number"
            | "Void"
            | "Math"
            | "StrictMath"
            | "System"
            | "Runtime"
            | "Process"
            | "Class"
            | "ClassLoader"
            | "Enum"
            | "Record"
            | "Throwable"
            | "Exception"
            | "Error"
            | "RuntimeException"
            | "IllegalArgumentException"
            | "IllegalStateException"
            | "NullPointerException"
            | "UnsupportedOperationException"
            | "IndexOutOfBoundsException"
            | "ArrayIndexOutOfBoundsException"
            | "StringIndexOutOfBoundsException"
            | "ClassCastException"
            | "NumberFormatException"
            | "ArithmeticException"
            | "AssertionError"
            | "InterruptedException"
            | "CloneNotSupportedException"
            | "ClassNotFoundException"
            | "ReflectiveOperationException"
            | "SecurityException"
            | "StackOverflowError"
            | "OutOfMemoryError"
            | "Override"
            | "Deprecated"
            | "SuppressWarnings"
            | "FunctionalInterface"
            | "SafeVarargs"
    )
}

/// The methods every Java class has from `java.lang.Object`.
pub fn is_java_object_method(name: &str) -> bool {
    matches!(
        name,
        "equals"
            | "hashCode"
            | "toString"
            | "getClass"
            | "clone"
            | "finalize"
            | "notify"
            | "notifyAll"
            | "wait"
    )
}

/// The methods every C# type has from `System.Object`.
pub fn is_cs_object_method(name: &str) -> bool {
    matches!(
        name,
        "Equals" | "GetHashCode" | "ToString" | "GetType" | "MemberwiseClone" | "ReferenceEquals"
    )
}

/// The simple name of a possibly qualified name.
pub fn simple(name: &str) -> &str {
    name.rsplit(['.', '/']).next().unwrap_or(name)
}

/// Known library supertypes of a library type, by simple names. `None`
/// when the type is not known here.
pub fn supertypes(name: &str) -> Option<&'static [&'static str]> {
    Some(match simple(name) {
        "Object" => &[],
        "String" => &[
            "CharSequence",
            "Comparable",
            "Serializable",
            "Object",
            "IEnumerable",
            "IComparable",
            "ICloneable",
            "IEquatable",
        ],
        "StringBuilder" | "StringBuffer" => {
            &["CharSequence", "Appendable", "Serializable", "Object"]
        }
        "Integer" | "Long" | "Short" | "Byte" | "Double" | "Float" => {
            &["Number", "Comparable", "Serializable", "Object"]
        }
        "Character" | "Boolean" => &["Comparable", "Serializable", "Object"],
        "ArrayList" | "LinkedList" | "Vector" | "Stack" | "CopyOnWriteArrayList" => &[
            "List",
            "Collection",
            "Iterable",
            "AbstractList",
            "AbstractCollection",
            "Deque",
            "Queue",
            "RandomAccess",
            "Cloneable",
            "Serializable",
            "Object",
        ],
        "List" => &["Collection", "Iterable", "Object"],
        "Set" | "Queue" => &["Collection", "Iterable", "Object"],
        "Deque" => &["Queue", "Collection", "Iterable", "Object"],
        "Collection" => &["Iterable", "Object"],
        "HashSet" | "LinkedHashSet" | "TreeSet" => &[
            "Set",
            "SortedSet",
            "NavigableSet",
            "Collection",
            "Iterable",
            "AbstractSet",
            "AbstractCollection",
            "Cloneable",
            "Serializable",
            "Object",
        ],
        "ArrayDeque" | "PriorityQueue" => &["Deque", "Queue", "Collection", "Iterable", "Object"],
        "HashMap" | "LinkedHashMap" | "TreeMap" | "IdentityHashMap" | "WeakHashMap"
        | "ConcurrentHashMap" => &[
            "Map",
            "AbstractMap",
            "HashMap",
            "SortedMap",
            "NavigableMap",
            "Cloneable",
            "Serializable",
            "Object",
        ],
        "Map" => &["Object"],
        "IOException" | "UncheckedIOException" => {
            &["Exception", "Throwable", "Serializable", "Object"]
        }
        "RuntimeException" => &["Exception", "Throwable", "Serializable", "Object"],
        "Exception" | "Error" => &["Throwable", "Serializable", "Object"],
        "IllegalArgumentException"
        | "IllegalStateException"
        | "NullPointerException"
        | "UnsupportedOperationException"
        | "IndexOutOfBoundsException"
        | "ClassCastException" => &[
            "RuntimeException",
            "Exception",
            "Throwable",
            "Serializable",
            "Object",
        ],
        _ => return None,
    })
}

/// A library type nothing else extends.
pub fn is_final(name: &str) -> bool {
    matches!(
        simple(name),
        "String"
            | "StringBuilder"
            | "StringBuffer"
            | "Integer"
            | "Long"
            | "Short"
            | "Byte"
            | "Double"
            | "Float"
            | "Character"
            | "Boolean"
            | "Math"
            | "Class"
            | "System"
            | "Void"
            | "Optional"
    )
}

/// The primitive a boxed type unboxes to, in Java.
pub fn unboxed(name: &str) -> Option<&'static str> {
    Some(match simple(name) {
        "Integer" => "int",
        "Long" => "long",
        "Short" => "short",
        "Byte" => "byte",
        "Character" => "char",
        "Boolean" => "boolean",
        "Double" => "double",
        "Float" => "float",
        _ => return None,
    })
}

/// The box of a Java primitive.
pub fn boxed(primitive: &str) -> Option<&'static str> {
    Some(match primitive {
        "int" => "Integer",
        "long" => "Long",
        "short" => "Short",
        "byte" => "Byte",
        "char" => "Character",
        "boolean" => "Boolean",
        "double" => "Double",
        "float" => "Float",
        _ => return None,
    })
}

/// The C# struct a keyword names (`int` is `System.Int32`).
pub fn cs_struct_of(primitive: &str) -> Option<&'static str> {
    Some(match primitive {
        "int" => "Int32",
        "uint" => "UInt32",
        "long" => "Int64",
        "ulong" => "UInt64",
        "short" => "Int16",
        "ushort" => "UInt16",
        "byte" => "Byte",
        "sbyte" => "SByte",
        "char" => "Char",
        "bool" => "Boolean",
        "double" => "Double",
        "float" => "Single",
        "decimal" => "Decimal",
        _ => return None,
    })
}

/// Is `from` converted to `to` implicitly, without boxing? Java widening
/// primitive conversions and C# implicit numeric conversions.
pub fn widens(from: &str, to: &str, csharp: bool) -> bool {
    if from == to {
        return true;
    }
    if csharp {
        matches!(
            (from, to),
            (
                "sbyte",
                "short" | "int" | "long" | "float" | "double" | "decimal"
            ) | (
                "byte",
                "short"
                    | "ushort"
                    | "int"
                    | "uint"
                    | "long"
                    | "ulong"
                    | "float"
                    | "double"
                    | "decimal"
            ) | ("short", "int" | "long" | "float" | "double" | "decimal")
                | (
                    "ushort",
                    "int" | "uint" | "long" | "ulong" | "float" | "double" | "decimal"
                )
                | ("int", "long" | "float" | "double" | "decimal")
                | ("uint", "long" | "ulong" | "float" | "double" | "decimal")
                | ("long" | "ulong", "float" | "double" | "decimal")
                | (
                    "char",
                    "ushort" | "int" | "uint" | "long" | "ulong" | "float" | "double" | "decimal"
                )
                | ("float", "double")
        )
    } else {
        matches!(
            (from, to),
            ("byte", "short" | "int" | "long" | "float" | "double")
                | ("short", "int" | "long" | "float" | "double")
                | ("char", "int" | "long" | "float" | "double")
                | ("int", "long" | "float" | "double")
                | ("long", "float" | "double")
                | ("float", "double")
        )
    }
}

/// Numeric primitives, for binary promotion.
pub fn numeric_rank(primitive: &str) -> Option<u8> {
    Some(match primitive {
        "byte" | "sbyte" | "short" | "ushort" | "char" | "int" => 1,
        "uint" => 2,
        "long" => 3,
        "ulong" => 4,
        "float" => 5,
        "double" => 6,
        "decimal" => 7,
        _ => return None,
    })
}

/// What a library member gives, in terms of the receiver's type arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gives {
    /// The receiver's type argument at this index.
    Arg(usize),
    /// The receiver's own type, arguments and all.
    Same,
    /// A library type of this simple name, with the receiver's type
    /// argument at the index as its one argument.
    Wrapping(&'static str, usize),
    /// `Map.Entry<K, V>` of a map, `KeyValuePair<K, V>` in C#.
    Entry,
    /// A library type of this simple name.
    Plain(&'static str),
    /// A primitive.
    Primitive(&'static str),
}

fn is_listlike(name: &str) -> bool {
    matches!(
        name,
        "List"
            | "ArrayList"
            | "LinkedList"
            | "Vector"
            | "Stack"
            | "CopyOnWriteArrayList"
            | "Collection"
            | "Set"
            | "HashSet"
            | "LinkedHashSet"
            | "TreeSet"
            | "SortedSet"
            | "NavigableSet"
            | "Queue"
            | "Deque"
            | "ArrayDeque"
            | "PriorityQueue"
            | "Iterable"
            | "IList"
            | "ICollection"
            | "IEnumerable"
            | "IReadOnlyList"
            | "IReadOnlyCollection"
            | "ISet"
            | "ReadOnlyCollection"
            | "ObservableCollection"
            | "ImmutableList"
            | "ImmutableArray"
            | "Span"
            | "ReadOnlySpan"
            | "Memory"
            | "ReadOnlyMemory"
            | "ArraySegment"
            | "ConcurrentQueue"
            | "ConcurrentStack"
            | "ConcurrentBag"
            | "BlockingCollection"
    )
}

fn is_maplike(name: &str) -> bool {
    matches!(
        name,
        "Map"
            | "HashMap"
            | "LinkedHashMap"
            | "TreeMap"
            | "SortedMap"
            | "NavigableMap"
            | "IdentityHashMap"
            | "WeakHashMap"
            | "ConcurrentHashMap"
            | "ConcurrentMap"
            | "Dictionary"
            | "IDictionary"
            | "IReadOnlyDictionary"
            | "SortedDictionary"
            | "SortedList"
            | "ConcurrentDictionary"
            | "ImmutableDictionary"
    )
}

/// The element a value of this library type gives when iterated or
/// indexed: the index of its type argument. A map gives its entries when
/// iterated and its values when indexed.
pub fn element(name: &str, indexed: bool) -> Option<Gives> {
    let name = simple(name);
    if is_listlike(name)
        || matches!(
            name,
            "Iterator" | "ListIterator" | "IEnumerator" | "Enumeration" | "Stream" | "Optional"
        )
    {
        return Some(Gives::Arg(0));
    }
    if is_maplike(name) {
        return Some(if indexed { Gives::Arg(1) } else { Gives::Entry });
    }
    None
}

/// What calling `method` with `arity` arguments on a value of the library
/// type `name` gives, where the table knows.
pub fn method_gives(name: &str, method: &str, arity: usize, csharp: bool) -> Option<Gives> {
    let name = simple(name);
    if is_listlike(name) || matches!(name, "Iterator" | "ListIterator" | "IEnumerator") {
        let gives = match (method, arity) {
            ("get", 1) | ("remove", 1)
                if matches!(
                    name,
                    "List"
                        | "ArrayList"
                        | "LinkedList"
                        | "Vector"
                        | "Stack"
                        | "CopyOnWriteArrayList"
                ) =>
            {
                // `remove(Object)` gives a boolean; only an index gives the
                // element, and the argument cannot be read here.
                if method == "remove" {
                    return None;
                }
                Gives::Arg(0)
            }
            ("set", 2) => Gives::Arg(0),
            (
                "getFirst" | "getLast" | "removeFirst" | "removeLast" | "peek" | "poll" | "pop"
                | "element" | "first" | "last" | "pollFirst" | "pollLast" | "peekFirst"
                | "peekLast" | "next" | "previous" | "remove",
                0,
            ) => Gives::Arg(0),
            ("iterator", 0) => Gives::Wrapping("Iterator", 0),
            ("listIterator", 0) => Gives::Wrapping("ListIterator", 0),
            ("descendingIterator", 0) => Gives::Wrapping("Iterator", 0),
            ("subList", 2) => Gives::Wrapping("List", 0),
            ("stream", 0) => Gives::Wrapping("Stream", 0),
            ("size", 0) => Gives::Primitive("int"),
            ("isEmpty" | "hasNext" | "hasPrevious", 0) => Gives::Primitive("boolean"),
            ("contains" | "add" | "containsAll" | "addAll" | "removeAll" | "retainAll", 1)
                if !csharp =>
            {
                Gives::Primitive("boolean")
            }
            // C#: LINQ over IEnumerable<T> and the members of List<T>.
            (
                "First" | "FirstOrDefault" | "Last" | "LastOrDefault" | "Single"
                | "SingleOrDefault" | "ElementAt" | "ElementAtOrDefault" | "Peek" | "Pop"
                | "Dequeue" | "Min" | "Max",
                _,
            ) if csharp => {
                if matches!(method, "Min" | "Max") && arity > 0 {
                    return None;
                }
                Gives::Arg(0)
            }
            (
                "Where" | "OrderBy" | "OrderByDescending" | "ThenBy" | "ThenByDescending" | "Skip"
                | "Take" | "SkipWhile" | "TakeWhile" | "Distinct" | "Reverse" | "Concat" | "Union"
                | "Intersect" | "Except" | "AsEnumerable" | "DefaultIfEmpty",
                _,
            ) if csharp => Gives::Wrapping("IEnumerable", 0),
            ("ToList", 0) if csharp => Gives::Wrapping("List", 0),
            ("ToArray", 0) if csharp => Gives::Wrapping("#array", 0),
            ("GetEnumerator", 0) if csharp => Gives::Wrapping("IEnumerator", 0),
            ("Any" | "All" | "Contains" | "Remove", _) if csharp => Gives::Primitive("bool"),
            ("Count", _) if csharp => Gives::Primitive("int"),
            ("IndexOf" | "FindIndex" | "LastIndexOf", _) if csharp => Gives::Primitive("int"),
            ("Find" | "FindLast", 1) if csharp => Gives::Arg(0),
            _ => return None,
        };
        return Some(gives);
    }
    if is_maplike(name) {
        let gives = match (method, arity) {
            (
                "get" | "remove" | "put" | "getOrDefault" | "putIfAbsent" | "computeIfAbsent"
                | "computeIfPresent" | "compute" | "merge" | "replace",
                _,
            ) if !csharp => Gives::Arg(1),
            ("keySet" | "navigableKeySet", 0) => Gives::Wrapping("Set", 0),
            ("values", 0) => Gives::Wrapping("Collection", 1),
            ("firstKey" | "lastKey" | "floorKey" | "ceilingKey" | "lowerKey" | "higherKey", _) => {
                Gives::Arg(0)
            }
            ("size", 0) => Gives::Primitive("int"),
            ("isEmpty" | "containsKey" | "containsValue", _) if !csharp => {
                Gives::Primitive("boolean")
            }
            ("ContainsKey" | "ContainsValue" | "TryGetValue" | "Remove" | "TryAdd", _)
                if csharp =>
            {
                Gives::Primitive("bool")
            }
            _ => return None,
        };
        return Some(gives);
    }
    let gives = match (name, method, arity) {
        ("Entry" | "KeyValuePair", "getKey", 0) => Gives::Arg(0),
        ("Entry" | "KeyValuePair", "getValue" | "setValue", _) => Gives::Arg(1),
        ("Optional", "get" | "orElse" | "orElseGet" | "orElseThrow", _) => Gives::Arg(0),
        ("Optional", "isPresent" | "isEmpty", 0) => Gives::Primitive("boolean"),
        (
            "ThreadLocal" | "WeakReference" | "SoftReference" | "AtomicReference" | "Supplier",
            "get",
            0,
        ) => Gives::Arg(0),
        ("Stream", "filter" | "sorted" | "distinct" | "limit" | "skip" | "peek", _) => Gives::Same,
        ("Stream", "findFirst" | "findAny", 0) => Gives::Wrapping("Optional", 0),
        ("Lazy" | "Task" | "ValueTask" | "Nullable", "GetValueOrDefault", _) => Gives::Arg(0),
        ("String", m, _) if !csharp => match m {
            "trim" | "strip" | "stripLeading" | "stripTrailing" | "toLowerCase" | "toUpperCase"
            | "substring" | "replace" | "replaceAll" | "replaceFirst" | "concat" | "intern"
            | "repeat" | "formatted" | "toString" | "valueOf" | "format" | "join" => {
                Gives::Plain("String")
            }
            "length"
            | "indexOf"
            | "lastIndexOf"
            | "compareTo"
            | "compareToIgnoreCase"
            | "hashCode"
            | "codePointAt" => Gives::Primitive("int"),
            "charAt" => Gives::Primitive("char"),
            "equals" | "equalsIgnoreCase" | "startsWith" | "endsWith" | "contains" | "isEmpty"
            | "isBlank" | "matches" | "regionMatches" => Gives::Primitive("boolean"),
            _ => return None,
        },
        ("String", m, _) if csharp => match m {
            "Trim" | "TrimStart" | "TrimEnd" | "ToLower" | "ToUpper" | "ToLowerInvariant"
            | "ToUpperInvariant" | "Substring" | "Replace" | "Insert" | "Remove" | "PadLeft"
            | "PadRight" | "Normalize" | "ToString" | "Format" | "Join" | "Concat" => {
                Gives::Plain("String")
            }
            "IndexOf" | "LastIndexOf" | "IndexOfAny" | "CompareTo" | "GetHashCode" => {
                Gives::Primitive("int")
            }
            "Equals" | "StartsWith" | "EndsWith" | "Contains" | "IsNullOrEmpty"
            | "IsNullOrWhiteSpace" => Gives::Primitive("bool"),
            _ => return None,
        },
        ("StringBuilder" | "StringBuffer", m, _) if !csharp => match m {
            "append" | "insert" | "reverse" | "delete" | "deleteCharAt" | "replace" => Gives::Same,
            "toString" | "substring" => Gives::Plain("String"),
            "length" | "indexOf" | "lastIndexOf" | "capacity" => Gives::Primitive("int"),
            "charAt" => Gives::Primitive("char"),
            _ => return None,
        },
        ("StringBuilder", m, _) if csharp => match m {
            "Append" | "AppendLine" | "AppendFormat" | "Insert" | "Remove" | "Replace"
            | "Clear" => Gives::Same,
            "ToString" => Gives::Plain("String"),
            _ => return None,
        },
        (_, "toString", 0) if !csharp => Gives::Plain("String"),
        (_, "hashCode", 0) if !csharp => Gives::Primitive("int"),
        (_, "equals", 1) if !csharp => Gives::Primitive("boolean"),
        (_, "ToString", 0) if csharp => Gives::Plain("String"),
        (_, "GetHashCode", 0) if csharp => Gives::Primitive("int"),
        (_, "Equals", 1) if csharp => Gives::Primitive("bool"),
        _ => return None,
    };
    Some(gives)
}

/// What reading the property `name` of a value of the C# library type
/// gives, where the table knows.
pub fn property_gives(name: &str, property: &str) -> Option<Gives> {
    let name = simple(name);
    Some(match (name, property) {
        ("KeyValuePair" | "Entry", "Key") => Gives::Arg(0),
        ("KeyValuePair" | "Entry", "Value") => Gives::Arg(1),
        ("IEnumerator" | "Enumerator", "Current") => Gives::Arg(0),
        ("Lazy" | "Nullable", "Value") => Gives::Arg(0),
        ("Task" | "ValueTask", "Result") => Gives::Arg(0),
        (n, "Keys") if is_maplike(n) => Gives::Wrapping("ICollection", 0),
        (n, "Values") if is_maplike(n) => Gives::Wrapping("ICollection", 1),
        (n, "Count" | "Length") if is_listlike(n) || is_maplike(n) => Gives::Primitive("int"),
        ("String", "Length") => Gives::Primitive("int"),
        _ => return None,
    })
}

/// Instance methods every C# value has.
const CS_OBJECT_METHODS: &[&str] = &[
    "Equals",
    "GetHashCode",
    "GetType",
    "ToString",
    "MemberwiseClone",
];

/// The instance methods of a C# library type, as .NET 8 declares them,
/// where the table knows the type. A method of the type is called in
/// preference to an extension method of the same name.
pub fn cs_instance_methods(name: &str) -> Option<&'static [&'static str]> {
    Some(match simple(name) {
        "Object" => &[],
        "String" => &[
            "Clone",
            "CompareTo",
            "Contains",
            "CopyTo",
            "EndsWith",
            "EnumerateRunes",
            "GetEnumerator",
            "GetPinnableReference",
            "GetTypeCode",
            "IndexOf",
            "IndexOfAny",
            "Insert",
            "IsNormalized",
            "LastIndexOf",
            "LastIndexOfAny",
            "Normalize",
            "PadLeft",
            "PadRight",
            "Remove",
            "Replace",
            "ReplaceLineEndings",
            "Split",
            "StartsWith",
            "Substring",
            "ToCharArray",
            "ToLower",
            "ToLowerInvariant",
            "ToUpper",
            "ToUpperInvariant",
            "Trim",
            "TrimEnd",
            "TrimStart",
            "TryCopyTo",
        ],
        "Type" | "TypeInfo" => &[
            "FindInterfaces",
            "FindMembers",
            "GetArrayRank",
            "GetConstructor",
            "GetConstructors",
            "GetCustomAttributes",
            "GetCustomAttributesData",
            "GetDefaultMembers",
            "GetElementType",
            "GetEnumName",
            "GetEnumNames",
            "GetEnumUnderlyingType",
            "GetEnumValues",
            "GetEnumValuesAsUnderlyingType",
            "GetEvent",
            "GetEvents",
            "GetField",
            "GetFields",
            "GetFunctionPointerCallingConventions",
            "GetFunctionPointerParameterTypes",
            "GetFunctionPointerReturnType",
            "GetGenericArguments",
            "GetGenericParameterConstraints",
            "GetGenericTypeDefinition",
            "GetInterface",
            "GetInterfaceMap",
            "GetInterfaces",
            "GetMember",
            "GetMemberWithSameMetadataDefinitionAs",
            "GetMembers",
            "GetMethod",
            "GetMethods",
            "GetNestedType",
            "GetNestedTypes",
            "GetOptionalCustomModifiers",
            "GetProperties",
            "GetProperty",
            "GetRequiredCustomModifiers",
            "HasSameMetadataDefinitionAs",
            "InvokeMember",
            "IsAssignableFrom",
            "IsAssignableTo",
            "IsDefined",
            "IsEnumDefined",
            "IsEquivalentTo",
            "IsInstanceOfType",
            "IsSubclassOf",
            "MakeArrayType",
            "MakeByRefType",
            "MakeGenericType",
            "MakePointerType",
            "AsType",
            "GetDeclaredEvent",
            "GetDeclaredField",
            "GetDeclaredMethod",
            "GetDeclaredMethods",
            "GetDeclaredNestedType",
            "GetDeclaredProperty",
        ],
        "MemberInfo" | "PropertyInfo" | "FieldInfo" | "MethodInfo" | "MethodBase"
        | "ConstructorInfo" | "EventInfo" => &[
            "GetCustomAttributes",
            "GetCustomAttributesData",
            "HasSameMetadataDefinitionAs",
            "IsDefined",
            "GetAccessors",
            "GetConstantValue",
            "GetGetMethod",
            "GetIndexParameters",
            "GetModifiedPropertyType",
            "GetOptionalCustomModifiers",
            "GetRawConstantValue",
            "GetRequiredCustomModifiers",
            "GetSetMethod",
            "GetValue",
            "SetValue",
            "GetModifiedFieldType",
            "GetValueDirect",
            "SetValueDirect",
            "GetBaseDefinition",
            "GetGenericArguments",
            "GetGenericMethodDefinition",
            "MakeGenericMethod",
            "CreateDelegate",
            "GetMethodBody",
            "GetMethodImplementationFlags",
            "GetParameters",
            "Invoke",
            "GetAddMethod",
            "GetRaiseMethod",
            "GetRemoveMethod",
            "GetOtherMethods",
            "AddEventHandler",
            "RemoveEventHandler",
        ],
        "Dictionary"
        | "IDictionary"
        | "IReadOnlyDictionary"
        | "SortedDictionary"
        | "ConcurrentDictionary" => &[
            "Add",
            "Clear",
            "ContainsKey",
            "ContainsValue",
            "CopyTo",
            "EnsureCapacity",
            "GetEnumerator",
            "GetObjectData",
            "OnDeserialization",
            "Remove",
            "TrimExcess",
            "TryAdd",
            "TryGetValue",
            "AddOrUpdate",
            "GetOrAdd",
            "ToArray",
            "TryRemove",
            "TryUpdate",
            "GetAlternateLookup",
            "TryGetAlternateLookup",
        ],
        "List" | "IList" | "ICollection" | "IReadOnlyList" | "IReadOnlyCollection" => &[
            "Add",
            "AddRange",
            "AsReadOnly",
            "BinarySearch",
            "Clear",
            "Contains",
            "ConvertAll",
            "CopyTo",
            "EnsureCapacity",
            "Exists",
            "Find",
            "FindAll",
            "FindIndex",
            "FindLast",
            "FindLastIndex",
            "ForEach",
            "GetEnumerator",
            "GetRange",
            "IndexOf",
            "Insert",
            "InsertRange",
            "LastIndexOf",
            "Remove",
            "RemoveAll",
            "RemoveAt",
            "RemoveRange",
            "Reverse",
            "Slice",
            "Sort",
            "ToArray",
            "TrimExcess",
            "TrueForAll",
        ],
        "IEnumerable" => &["GetEnumerator"],
        "StringBuilder" => &[
            "Append",
            "AppendFormat",
            "AppendJoin",
            "AppendLine",
            "Clear",
            "CopyTo",
            "EnsureCapacity",
            "GetChunks",
            "Insert",
            "Remove",
            "Replace",
        ],
        _ => return None,
    })
}

/// Does a C# library type have an instance method of this name? `None`
/// when the table does not know the type.
pub fn cs_has_instance_method(type_name: &str, method: &str) -> Option<bool> {
    if CS_OBJECT_METHODS.contains(&method) {
        return Some(true);
    }
    cs_instance_methods(type_name).map(|methods| methods.contains(&method))
}
