//! JavaScript call resolution: CommonJS modules, where `require` returns
//! whatever the required file assigns to `module.exports`.

mod common;

use common::{assert_target, assert_unlinked, call, index};

#[test]
fn a_class_assigned_to_module_exports_is_what_require_returns() {
    let calls = index(&[
        (
            "lib/sender.js",
            "class Sender {\n\
             \x20 send(data) { return data }\n\
             \x20 static frame(data) { return data }\n\
             }\n\
             module.exports = Sender;\n",
        ),
        (
            "lib/socket.js",
            "const Sender = require('./sender');\n\
             function open() {\n\
             \x20 const sender = new Sender();\n\
             \x20 sender.send('x');\n\
             \x20 return Sender.frame('y');\n\
             }\n\
             module.exports = open;\n",
        ),
    ]);
    assert_target(&calls, "lib/socket.js", 3, "Sender", "lib/sender.js:Sender");
    assert_target(
        &calls,
        "lib/socket.js",
        4,
        "sender.send",
        "lib/sender.js:Sender.send",
    );
    assert_target(
        &calls,
        "lib/socket.js",
        5,
        "Sender.frame",
        "lib/sender.js:Sender.frame",
    );
}

#[test]
fn a_function_assigned_to_module_exports_is_called_through_require() {
    let calls = index(&[
        (
            "lib/stream.js",
            "function createStream(socket) { return socket }\n\
             module.exports = createStream;\n",
        ),
        (
            "test/stream.test.js",
            "const createStream = require('../lib/stream');\n\
             createStream(1);\n",
        ),
    ]);
    assert_target(
        &calls,
        "test/stream.test.js",
        2,
        "createStream",
        "lib/stream.js:createStream",
    );
}

#[test]
fn require_of_a_directory_reads_its_index() {
    let calls = index(&[
        (
            "index.js",
            "const WebSocket = require('./lib/websocket');\n\
             module.exports = WebSocket;\n",
        ),
        (
            "lib/websocket.js",
            "class WebSocket {\n\
             \x20 close() {}\n\
             }\n\
             module.exports = WebSocket;\n",
        ),
        (
            "test/a.test.js",
            "const WebSocket = require('..');\n\
             const ws = new WebSocket();\n\
             ws.close();\n",
        ),
        (
            "test/b.test.js",
            "const WebSocket = require('../');\n\
             new WebSocket().close();\n",
        ),
    ]);
    assert_target(
        &calls,
        "test/a.test.js",
        2,
        "WebSocket",
        "lib/websocket.js:WebSocket",
    );
    assert_target(
        &calls,
        "test/a.test.js",
        3,
        "ws.close",
        "lib/websocket.js:WebSocket.close",
    );
    assert_target(
        &calls,
        "test/b.test.js",
        2,
        "newWebSocket().close",
        "lib/websocket.js:WebSocket.close",
    );
}

#[test]
fn properties_of_an_object_assigned_to_module_exports() {
    let calls = index(&[
        (
            "lib/extension.js",
            "function parse(header) { return header }\n\
             function format(list) { return list }\n\
             function _mask(a) { return a }\n\
             module.exports = { parse, format, mask: _mask };\n",
        ),
        (
            "lib/use.js",
            "const extension = require('./extension');\n\
             const { format, mask } = require('./extension');\n\
             function run() {\n\
             \x20 extension.parse('a');\n\
             \x20 format([]);\n\
             \x20 mask(1);\n\
             \x20 return extension.mask(2);\n\
             }\n",
        ),
    ]);
    assert_target(
        &calls,
        "lib/use.js",
        4,
        "extension.parse",
        "lib/extension.js:parse",
    );
    assert_target(&calls, "lib/use.js", 5, "format", "lib/extension.js:format");
    assert_target(&calls, "lib/use.js", 6, "mask", "lib/extension.js:_mask");
    assert_target(
        &calls,
        "lib/use.js",
        7,
        "extension.mask",
        "lib/extension.js:_mask",
    );
}

#[test]
fn names_assigned_to_exports_one_by_one() {
    let calls = index(&[
        (
            "lib/util.js",
            "function tidy() {}\n\
             function sweep() {}\n\
             exports.tidy = tidy;\n\
             module.exports.sweep = sweep;\n",
        ),
        (
            "lib/use.js",
            "const util = require('./util');\n\
             util.tidy();\n\
             util.sweep();\n",
        ),
    ]);
    assert_target(&calls, "lib/use.js", 2, "util.tidy", "lib/util.js:tidy");
    assert_target(&calls, "lib/use.js", 3, "util.sweep", "lib/util.js:sweep");
}

#[test]
fn an_export_assigned_again_under_a_condition_is_not_linked() {
    // `mask` is `_mask` unless the native helper loads, when it is
    // replaced: which function runs depends on the platform.
    let calls = index(&[
        (
            "lib/buffer.js",
            "function _mask(a) { return a }\n\
             module.exports = { mask: _mask };\n\
             if (process.env.NATIVE) {\n\
             \x20 module.exports.mask = function (a) { return a };\n\
             }\n",
        ),
        (
            "lib/use.js",
            "const { mask } = require('./buffer');\n\
             const buffer = require('./buffer');\n\
             mask(1);\n\
             buffer.mask(2);\n",
        ),
    ]);
    assert_unlinked(&calls, "lib/use.js", 3, "mask", "ambiguous");
    assert_unlinked(&calls, "lib/use.js", 4, "buffer.mask", "ambiguous");
}

#[test]
fn a_field_assigned_in_a_method_keeps_the_type_it_is_given() {
    // A JavaScript class declares its fields by assigning them; `null`
    // until the socket is set says nothing about what is stored later.
    let calls = index(&[
        (
            "lib/sender.js",
            "class Sender {\n\
             \x20 close() {}\n\
             }\n\
             module.exports = Sender;\n",
        ),
        (
            "lib/websocket.js",
            "const Sender = require('./sender');\n\
             class WebSocket {\n\
             \x20 constructor() {\n\
             \x20   this._sender = null;\n\
             \x20 }\n\
             \x20 setSocket(socket) {\n\
             \x20   this._sender = new Sender(socket);\n\
             \x20 }\n\
             \x20 close() {\n\
             \x20   this._sender.close();\n\
             \x20 }\n\
             }\n\
             module.exports = WebSocket;\n",
        ),
    ]);
    assert_target(
        &calls,
        "lib/websocket.js",
        10,
        "this._sender.close",
        "lib/sender.js:Sender.close",
    );
}

#[test]
fn a_field_assigned_two_classes_is_either() {
    // Each assignment adds a type the field can hold; the first one seen
    // is not the field's type. The call runs either class's `run`.
    let calls = index(&[(
        "lib/pool.js",
        "class Fast {\n\
         \x20 run() {}\n\
         }\n\
         class Slow {\n\
         \x20 run() {}\n\
         }\n\
         class Pool {\n\
         \x20 quick() { this.worker = new Fast(); }\n\
         \x20 careful() { this.worker = new Slow(); }\n\
         \x20 go() { this.worker.run(); }\n\
         }\n",
    )]);
    let run = call(&calls, "lib/pool.js", 10, "this.worker.run");
    assert_eq!(run.resolution, "receiver_union", "{run:?}");
    assert_eq!(
        run.targets,
        ["lib/pool.js:Fast.run", "lib/pool.js:Slow.run"],
        "{run:?}"
    );
}

#[test]
fn a_field_also_given_a_value_of_unknown_type_is_unknown() {
    // The constructor stores whatever it was passed: after it, the field
    // may hold anything, not only what `reset` stores.
    let calls = index(&[(
        "lib/pool.js",
        "class Fast {\n\
         \x20 run() {}\n\
         }\n\
         class Pool {\n\
         \x20 constructor(worker) { this.worker = worker; }\n\
         \x20 reset() { this.worker = new Fast(); }\n\
         \x20 go() { this.worker.run(); }\n\
         }\n",
    )]);
    assert_unlinked(&calls, "lib/pool.js", 7, "this.worker.run", "unknown");
}
