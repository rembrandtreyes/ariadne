'use strict';

// Checks of the platform table: `node test.js`.

const assert = require('assert');
const { asset } = require('./platform');

assert.deepStrictEqual(asset('linux', 'x64'), {
  target: 'x86_64-unknown-linux-gnu',
  file: 'ariadne-x86_64-unknown-linux-gnu.tar.gz',
  binary: 'ariadne',
});
assert.strictEqual(asset('darwin', 'arm64').file, 'ariadne-aarch64-apple-darwin.tar.gz');
assert.strictEqual(asset('darwin', 'x64').file, 'ariadne-x86_64-apple-darwin.tar.gz');
assert.strictEqual(asset('linux', 'arm64').file, 'ariadne-aarch64-unknown-linux-gnu.tar.gz');
assert.deepStrictEqual(asset('win32', 'x64'), {
  target: 'x86_64-pc-windows-msvc',
  file: 'ariadne-x86_64-pc-windows-msvc.zip',
  binary: 'ariadne.exe',
});
assert.strictEqual(asset('freebsd', 'x64'), null);
assert.strictEqual(asset('linux', 'ia32'), null);
console.log('ok');
