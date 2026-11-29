# Parser plugins

A plugin teaches Ariadne to read a language it has no parser for. It is a
WebAssembly module that is handed one file's text and returns the symbols,
imports and calls it found. Ariadne stores those like the output of its
own parsers, so the files appear in search, in `impact` and `trace`, and
their calls are resolved.

Plugins need a build with the plugin runtime, which is not in the default
build:

```bash
cargo install --git https://github.com/rembrandtreyes/ariadne --features plugins
```

A build without it leaves plugin files unindexed and says so when it finds
plugins installed.

## What a plugin implements

Two functions, defined in [`src/plugins/wit/ariadne-plugin.wit`](../src/plugins/wit/ariadne-plugin.wit):

```wit
get-info: func() -> language-info;
parse-file: func(source: string, file-path: string) -> parse-result;
```

- `get-info` names the language and the file extensions the plugin reads.
- `parse-file` gets the text of one file and its path, and returns
  `symbols` (name, qualified name, kind, first and last line, signature),
  `imports` and `calls` (the calling function's name, the name called, the
  line).

## Writing one

[`examples/ariadne-lua`](../examples/ariadne-lua) is a complete plugin for
Lua in one file. To start your own:

```bash
ariadne plugin init mylang          # writes ariadne-mylang/
cd ariadne-mylang
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown
```

The scaffold is a working plugin that reports nothing: fill in
`get_info` and `parse_file` in `src/lib.rs`. No other tool is needed;
Ariadne wraps the module `cargo` writes into the component it loads. A
component built with `cargo component` is accepted as well.

## Installing

```bash
# for one repository
mkdir -p .ariadne/plugins
cp target/wasm32-unknown-unknown/release/ariadne_mylang.wasm .ariadne/plugins/

# or for every repository you index
ariadne plugin install target/wasm32-unknown-unknown/release/ariadne_mylang.wasm
```

Then `ariadne index`. Plugins of the repository's `.ariadne/plugins` are
loaded first, then those of `~/.ariadne/plugins`, each directory in name
order. The first plugin to claim an extension has it. An extension one of
Ariadne's own parsers reads is never given to a plugin.

## What Ariadne does with the result

- Files a plugin reads are discovered under the same exclusions as any
  other (`.gitignore`, `exclude` in `ariadne.toml`) and stored with the
  language name the plugin gives.
- Symbols, imports and calls go through the same ingestion as built-in
  parsers. Calls are resolved by the rules for languages without a typed
  resolver: scope, imports, and a name the repository defines once
  ([`RESOLUTION.md`](RESOLUTION.md)).
- A file that changes is read again by the server and the watcher, as any
  file is.
- A plugin that cannot be loaded, or that fails on a file, is reported in
  the log and skipped. The index is built either way.

## What a plugin can do

Nothing but compute. The module is given no imports: no filesystem, no
network, no clock, no environment. Each call runs in a fresh instance with
a budget of instructions and at most 512 MB of memory, and ends when
either runs out. A repository can carry a plugin in `.ariadne/plugins`;
indexing that repository runs it under those limits.

## Limits

- One call into the plugin per file, each starting a fresh instance.
  Indexing plugin files is slower than indexing built-in languages; how
  much has not been measured.
- A plugin reports calls by name. It cannot give the type of a receiver, so
  calls it reports are never resolved by type.
- API endpoints and API calls in the interface are accepted and not yet
  stored.
