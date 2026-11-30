"""Minimal writer for SCIP index files, the counterpart of `scip.py`.

For compilers that have no SCIP indexer to install here: a script reads the
compiler's own answers (libclang's AST, Swift's index store) and writes them
in the form the harness already reads. Only the fields `scip.py` decodes are
written; field numbers follow scip.proto.

    index = Index()
    doc = index.document("src/a.c", "c")
    doc.define("clang . . . `a.c`/helper().", line, col, end_col, enclosing=(l0, c0, l1, c1))
    doc.refer("clang . . . `a.c`/helper().", line, col, end_col)
    index.write(path)

Lines and columns are 0-based; columns count UTF-8 bytes.
"""

ROLE_DEFINITION = 0x1


def _varint(value):
    out = bytearray()
    while True:
        byte = value & 0x7F
        value >>= 7
        if value:
            out.append(byte | 0x80)
        else:
            out.append(byte)
            return bytes(out)


def _field(number, wire, payload):
    return _varint((number << 3) | wire) + payload


def _bytes(number, data):
    return _field(number, 2, _varint(len(data)) + data)


def _string(number, text):
    return _bytes(number, text.encode("utf-8"))


def _packed(number, values):
    return _bytes(number, b"".join(_varint(v) for v in values))


def escape(name):
    """A descriptor name; backticks around anything but a plain identifier."""
    if name and all(ch.isalnum() or ch in "_+-$" for ch in name):
        return name
    return "`" + name.replace("`", "``") + "`"


def symbol(scheme, descriptors):
    """`scheme . . . descriptors`: no package manager, name or version."""
    return f"{scheme} . . . {descriptors}"


class Document:
    def __init__(self, path, language):
        self.path = path
        self.language = language
        self._occurrences = []
        self._symbols = {}

    def _occurrence(self, sym, line, col, end_col, roles, enclosing):
        body = _packed(1, [line, col, end_col]) + _string(2, sym)
        if roles:
            body += _field(3, 0, _varint(roles))
        if enclosing is not None:
            body += _packed(7, list(enclosing))
        self._occurrences.append(body)

    def define(self, sym, line, col, end_col, enclosing=None, kind=0, display_name=""):
        """A definition; `enclosing` is the extent of the whole item."""
        self._occurrence(sym, line, col, end_col, ROLE_DEFINITION, enclosing)
        info = _string(1, sym)
        if kind:
            info += _field(5, 0, _varint(kind))
        if display_name:
            info += _string(6, display_name)
        self._symbols.setdefault(sym, info)

    def refer(self, sym, line, col, end_col):
        self._occurrence(sym, line, col, end_col, 0, None)

    def copy(self, occ):
        """An occurrence read by `scip.py`, written back as it was."""
        if occ.end_line == occ.line:
            span = [occ.line, occ.col, occ.end_col]
        else:
            span = [occ.line, occ.col, occ.end_line, occ.end_col]
        body = _packed(1, span) + _string(2, occ.symbol)
        if occ.roles:
            body += _field(3, 0, _varint(occ.roles))
        if occ.enclosing is not None:
            body += _packed(7, list(occ.enclosing))
        self._occurrences.append(body)

    def encode(self):
        body = _string(1, self.path) + _string(4, self.language)
        body += b"".join(_bytes(2, occ) for occ in self._occurrences)
        body += b"".join(_bytes(3, info) for info in self._symbols.values())
        return body


class Index:
    def __init__(self):
        self._documents = {}

    def document(self, path, language):
        doc = self._documents.get(path)
        if doc is None:
            doc = self._documents[path] = Document(path, language)
        return doc

    def write(self, path):
        with open(path, "wb") as handle:
            for name in sorted(self._documents):
                handle.write(_bytes(2, self._documents[name].encode()))
