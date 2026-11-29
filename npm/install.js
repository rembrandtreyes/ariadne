'use strict';

// Runs after `npm install`: fetches the release binary for this platform,
// checks it against the release's checksums.txt, and unpacks it into
// vendor/. Nothing is run from the download.
//
// ARIADNE_DOWNLOAD_BASE names where the release files are: a URL, or a
// local directory holding them (used to try a release before it is
// published). ARIADNE_SKIP_DOWNLOAD=1 skips the download altogether.

const crypto = require('crypto');
const fs = require('fs');
const https = require('https');
const os = require('os');
const path = require('path');
const { execFileSync } = require('child_process');

const { asset } = require('./platform');
const { version } = require('./package.json');

const REPO = 'rembrandtreyes/ariadne';
const VENDOR = path.join(__dirname, 'vendor');

function download(url, redirects = 5) {
  return new Promise((resolve, reject) => {
    https
      .get(url, { headers: { 'User-Agent': 'ariadne-graph-installer' } }, (res) => {
        if (res.statusCode >= 300 && res.statusCode < 400 && res.headers.location && redirects > 0) {
          res.resume();
          resolve(download(res.headers.location, redirects - 1));
          return;
        }
        if (res.statusCode !== 200) {
          res.resume();
          reject(new Error(`${url}: HTTP ${res.statusCode}`));
          return;
        }
        const chunks = [];
        res.on('data', (chunk) => chunks.push(chunk));
        res.on('end', () => resolve(Buffer.concat(chunks)));
      })
      .on('error', reject);
  });
}

async function fetchFile(base, name) {
  if (/^https?:\/\//.test(base)) {
    return download(`${base}/${name}`);
  }
  return fs.readFileSync(path.join(base.replace(/^file:\/\//, ''), name));
}

async function main() {
  if (process.env.ARIADNE_SKIP_DOWNLOAD === '1') {
    return;
  }
  const wanted = asset(process.platform, process.arch);
  if (!wanted) {
    throw new Error(`no Ariadne binary for ${process.platform}-${process.arch}; build from source: https://github.com/${REPO}`);
  }
  const base = process.env.ARIADNE_DOWNLOAD_BASE || `https://github.com/${REPO}/releases/download/v${version}`;

  const archive = await fetchFile(base, wanted.file);
  const sums = (await fetchFile(base, 'checksums.txt')).toString('utf8');
  const line = sums.split(/\r?\n/).find((l) => l.trim().endsWith(` ${wanted.file}`));
  if (!line) {
    throw new Error(`checksums.txt does not list ${wanted.file}; refusing to install an unchecked binary`);
  }
  const expected = line.trim().split(/\s+/)[0].toLowerCase();
  const actual = crypto.createHash('sha256').update(archive).digest('hex');
  if (expected !== actual) {
    throw new Error(`checksum mismatch for ${wanted.file}: expected ${expected}, got ${actual}`);
  }

  const work = fs.mkdtempSync(path.join(os.tmpdir(), 'ariadne-'));
  try {
    const packed = path.join(work, wanted.file);
    fs.writeFileSync(packed, archive);
    if (process.platform === 'win32') {
      // Not `tar`: with Git for Windows on PATH that is GNU tar, which
      // reads the `C:` of a path as the name of a remote host.
      execFileSync(
        'powershell.exe',
        ['-NoProfile', '-NonInteractive', '-Command', 'Expand-Archive', '-LiteralPath', packed, '-DestinationPath', work, '-Force'],
        { stdio: 'inherit' }
      );
    } else {
      execFileSync('tar', ['-xzf', packed, '-C', work], { stdio: 'inherit' });
    }
    fs.mkdirSync(VENDOR, { recursive: true });
    const destination = path.join(VENDOR, wanted.binary);
    fs.copyFileSync(path.join(work, wanted.binary), destination);
    fs.chmodSync(destination, 0o755);
  } finally {
    fs.rmSync(work, { recursive: true, force: true });
  }
}

main().catch((error) => {
  console.error(`ariadne-graph: ${error.message}`);
  process.exit(1);
});
