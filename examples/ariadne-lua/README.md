# ariadne-lua

An example Ariadne parser plugin: Lua, read line by line. It shows the
shape of a plugin, and it is the plugin Ariadne's own tests build and
index with (`tests/test_plugins.rs`).

```bash
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown
mkdir -p /path/to/repo/.ariadne/plugins
cp target/wasm32-unknown-unknown/release/ariadne_lua.wasm /path/to/repo/.ariadne/plugins/
```

Then, with an `ariadne` built with `--features plugins`, `ariadne index`
in that repository reads its `.lua` files.

`wit/ariadne-plugin.wit` is a copy of the interface in
`src/plugins/wit/`; a test keeps the two the same. See
[`docs/PLUGINS.md`](../../docs/PLUGINS.md).
