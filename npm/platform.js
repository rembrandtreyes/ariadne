'use strict';

// Which release file holds the binary for a platform. One place, so the
// installer and its test agree.

const TARGETS = {
  'darwin-x64': 'x86_64-apple-darwin',
  'darwin-arm64': 'aarch64-apple-darwin',
  'linux-x64': 'x86_64-unknown-linux-gnu',
  'linux-arm64': 'aarch64-unknown-linux-gnu',
  // The x64 build runs on Windows on ARM under emulation.
  'win32-x64': 'x86_64-pc-windows-msvc',
  'win32-arm64': 'x86_64-pc-windows-msvc',
};

function asset(platform, arch) {
  const target = TARGETS[`${platform}-${arch}`];
  if (!target) {
    return null;
  }
  const windows = platform === 'win32';
  return {
    target,
    file: `ariadne-${target}.${windows ? 'zip' : 'tar.gz'}`,
    binary: windows ? 'ariadne.exe' : 'ariadne',
  };
}

module.exports = { asset };
