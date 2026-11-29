#!/usr/bin/env node
'use strict';

// Hands over to the binary the installer unpacked.

const path = require('path');
const { spawnSync } = require('child_process');

const { asset } = require('../platform');

const wanted = asset(process.platform, process.arch);
const binary = wanted && path.join(__dirname, '..', 'vendor', wanted.binary);

const result = binary ? spawnSync(binary, process.argv.slice(2), { stdio: 'inherit' }) : { error: new Error('unsupported platform') };
if (result.error) {
  console.error(`ariadne-graph: cannot run the ariadne binary (${result.error.message}).`);
  console.error('Reinstall the package, or build from source: https://github.com/rembrandtreyes/ariadne');
  process.exit(1);
}
process.exit(result.status === null ? 1 : result.status);
