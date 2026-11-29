"""Minimal reader for SCIP index files (https://github.com/sourcegraph/scip).

SCIP indexes are protobuf messages. This module decodes only the fields the
oracle harness needs, with no third-party dependency. Field numbers follow
scip.proto:

    Index:             metadata=1, documents=2, external_symbols=3
    Document:          relative_path=1, occurrences=2, symbols=3, language=4
    Occurrence:        range=1 (packed int32), symbol=2, symbol_roles=3,
                       enclosing_range=7 (packed int32)
    SymbolInformation: symbol=1, relationships=4, kind=5, display_name=6,
                       enclosing_symbol=8
    Relationship:      symbol=1, is_reference=2, is_implementation=3,
                       is_type_definition=4, is_definition=5
"""

from dataclasses import dataclass, field

ROLE_DEFINITION = 0x1
ROLE_IMPORT = 0x2


def _varint(buf, pos):
    result = 0
    shift = 0
    while True:
        byte = buf[pos]
        pos += 1
        result |= (byte & 0x7F) << shift
        if not byte & 0x80:
            return result, pos
        shift += 7


def _fields(buf):
    """Yield (field_number, wire_type, value) for one message."""
    pos = 0
    end = len(buf)
    while pos < end:
        key, pos = _varint(buf, pos)
        number, wire = key >> 3, key & 7
        if wire == 0:
            value, pos = _varint(buf, pos)
        elif wire == 2:
            length, pos = _varint(buf, pos)
            value = buf[pos : pos + length]
            pos += length
        elif wire == 1:
            value = buf[pos : pos + 8]
            pos += 8
        elif wire == 5:
            value = buf[pos : pos + 4]
            pos += 4
        else:
            raise ValueError(f"unsupported protobuf wire type {wire}")
        yield number, wire, value


def _packed_ints(buf):
    values = []
    pos = 0
    while pos < len(buf):
        value, pos = _varint(buf, pos)
        values.append(value)
    return values


@dataclass
class Occurrence:
    """One symbol occurrence. Lines and columns are 0-based."""

    line: int
    col: int
    end_line: int
    end_col: int
    symbol: str
    roles: int
    enclosing: tuple = None  # (start_line, start_col, end_line, end_col)

    @property
    def is_definition(self):
        return bool(self.roles & ROLE_DEFINITION)


@dataclass
class SymbolInfo:
    symbol: str
    kind: int = 0
    display_name: str = ""
    enclosing_symbol: str = ""
    implements: list = field(default_factory=list)


@dataclass
class Document:
    path: str
    language: str = ""
    occurrences: list = field(default_factory=list)
    symbols: dict = field(default_factory=dict)


def _range(values):
    if len(values) == 3:
        return values[0], values[1], values[0], values[2]
    if len(values) == 4:
        return tuple(values)
    return None


def _occurrence(buf):
    span = None
    symbol = ""
    roles = 0
    enclosing = None
    for number, wire, value in _fields(buf):
        if number == 1:
            span = _range(_packed_ints(value) if wire == 2 else [value])
        elif number == 2:
            symbol = bytes(value).decode("utf-8", "replace")
        elif number == 3:
            roles = value
        elif number == 7:
            enclosing = _range(_packed_ints(value) if wire == 2 else [value])
    if span is None:
        return None
    return Occurrence(span[0], span[1], span[2], span[3], symbol, roles, enclosing)


def _symbol_info(buf):
    info = SymbolInfo("")
    for number, wire, value in _fields(buf):
        if number == 1:
            info.symbol = bytes(value).decode("utf-8", "replace")
        elif number == 5:
            info.kind = value
        elif number == 6:
            info.display_name = bytes(value).decode("utf-8", "replace")
        elif number == 8:
            info.enclosing_symbol = bytes(value).decode("utf-8", "replace")
        elif number == 4:
            target = ""
            implementation = False
            for rel_number, _, rel_value in _fields(value):
                if rel_number == 1:
                    target = bytes(rel_value).decode("utf-8", "replace")
                elif rel_number == 3:
                    implementation = bool(rel_value)
            if implementation and target:
                info.implements.append(target)
    return info


def _document(buf):
    doc = Document("")
    for number, _, value in _fields(buf):
        if number == 1:
            doc.path = bytes(value).decode("utf-8", "replace")
        elif number == 4:
            doc.language = bytes(value).decode("utf-8", "replace")
        elif number == 2:
            occurrence = _occurrence(value)
            if occurrence is not None:
                doc.occurrences.append(occurrence)
        elif number == 3:
            info = _symbol_info(value)
            doc.symbols[info.symbol] = info
    return doc


def read_index(path):
    """Return the list of Documents in a SCIP index file."""
    with open(path, "rb") as handle:
        data = memoryview(handle.read())
    documents = []
    for number, _, value in _fields(data):
        if number == 2:
            documents.append(_document(value))
    return documents


def is_local(symbol):
    """Local symbols (`local 12`) are scoped to one document."""
    return symbol.startswith("local ")


def descriptor_name(symbol):
    """The last descriptor's name, e.g. `new` for `… Foo#new().`."""
    if is_local(symbol):
        return ""
    tail = symbol.rsplit(" ", 1)[-1] if " " in symbol else symbol
    tail = tail.rstrip(".#:/")
    if tail.endswith(")"):
        tail = tail[: tail.rfind("(")]
    # Names may be backtick-escaped: `<constructor>`.
    if tail.endswith("`"):
        start = tail.rfind("`", 0, len(tail) - 1)
        return tail[start + 1 : -1]
    for sep in ("#", ".", "/", ":", "]", ")"):
        if sep in tail:
            tail = tail.rsplit(sep, 1)[-1]
    return tail


def is_callable(symbol):
    """Functions and methods end in a method descriptor: `name().`."""
    return symbol.endswith(").")
