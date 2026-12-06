const { execFileSync } = require('node:child_process');
const { chmod, copyFile, mkdir, mkdtemp, readFile, rm, writeFile } = require('node:fs/promises');
const { createHash } = require('node:crypto');
const { tmpdir } = require('node:os');
const path = require('node:path');

const mmseqsRelease = 'https://github.com/soedinglab/MMseqs2/releases/download/18-8cc5c';
const mmseqsBuilds = {
  linux: ['mmseqs-linux-sse41.tar.gz', '0ece6a6af8f5d198bccabc98cb5fddfc9212ce04bb332e486bfdcc468c0d7b08'],
  win32: ['mmseqs-win64.zip', '9752087ca4e25e93b830775832a75044dc94ae348d66d4681f9ff0355eecfcbf'],
};

const release = 'https://github.com/mamba-org/micromamba-releases/releases/download/2.10.0-0';
const builds = {
  linux: ['micromamba-linux-64', '701f39c06f8e6a670a0e186c8479b9e5c0502a2f0cda6cef65d83bdd2875e8bd'],
  win32: ['micromamba-win-64.exe', 'f8b4284bd4eb1134122eaf93b3ea6c7be567e596de5829e1a6f478e34e41974a'],
};

const hash = bytes => createHash('sha256').update(bytes).digest('hex');

async function downloadVerified(url, digest, name) {
  const response = await fetch(url, { signal: AbortSignal.timeout(600_000) });
  if (!response.ok) throw new Error(`${name} download failed: HTTP ${response.status}`);
  const bytes = Buffer.from(await response.arrayBuffer());
  if (hash(bytes) !== digest) throw new Error(`${name} checksum mismatch.`);
  return bytes;
}

async function stageMmseqs(output, platform) {
  const [archive, digest] = mmseqsBuilds[platform];
  const binary = platform === 'win32' ? 'mmseqs.exe' : 'mmseqs';
  const dependencies = platform === 'win32' ? [
    'cygbz2-1.dll', 'cyggomp-1.dll', 'cygwin1.dll', 'cyggcc_s-seh-1.dll', 'cygz.dll',
  ] : [];
  const temporary = await mkdtemp(path.join(tmpdir(), 'vydra-mmseqs-'));
  try {
    const file = path.join(temporary, archive);
    await writeFile(file, await downloadVerified(`${mmseqsRelease}/${archive}`, digest, 'MMseqs2'));
    const files = ['LICENSE.md', ...[binary, ...dependencies].map(name => `bin/${name}`)];
    if (platform === 'win32') execFileSync('python', ['-m', 'zipfile', '-e', file, temporary]);
    else execFileSync('tar', ['-xf', file, '-C', temporary, ...files.map(name => `mmseqs/${name}`)]);
    const destination = path.join(output, 'mmseqs');
    await rm(destination, { recursive: true, force: true });
    await mkdir(path.join(destination, 'bin'), { recursive: true });
    for (const name of files) {
      await copyFile(path.join(temporary, 'mmseqs', name), path.join(destination, name));
    }
    if (platform === 'linux') await chmod(path.join(destination, 'bin', binary), 0o755);
  } finally {
    await rm(temporary, { recursive: true, force: true });
  }
}

async function stage() {
  const platform = process.argv[2]?.match(/^--platform=(linux|win32)$/)?.[1] || process.platform;
  if (process.arch !== 'x64' || !builds[platform]) throw new Error('Use a Linux or Windows x64 build machine.');
  const source = path.resolve(__dirname, '..');
  const output = path.join(__dirname, 'resources');
  const tracked = execFileSync('git', ['ls-files', '-z', 'vydra_core'], { cwd: source, encoding: 'utf8' });
  await mkdir(output, { recursive: true });
  // Remove the other platform's dependency when staging cross-platform locally.
  await rm(path.join(output, platform === 'win32' ? 'micromamba' : 'micromamba.exe'), { force: true });
  for (const relative of tracked.split('\0').filter(Boolean)) {
    const destination = path.join(output, relative);
    await mkdir(path.dirname(destination), { recursive: true });
    await copyFile(path.join(source, relative), destination);
  }
  for (const name of ['requirements.txt', 'desktop_bootstrap.py', 'setup-assets.json']) {
    await copyFile(path.join(__dirname, name), path.join(output, name));
  }
  await copyFile(path.join(__dirname, 'third-party', 'micromamba-LICENSE.txt'), path.join(output, 'micromamba-LICENSE.txt'));
  await copyFile(path.join(__dirname, 'assets', 'vydra.png'), path.join(output, 'vydra.png'));
  const [asset, digest] = builds[platform];
  const target = path.join(output, platform === 'win32' ? 'micromamba.exe' : 'micromamba');
  let bytes = await readFile(target).catch(error => {
    if (error.code !== 'ENOENT') throw error;
    return Buffer.alloc(0);
  });
  if (hash(bytes) !== digest) {
    bytes = await downloadVerified(`${release}/${asset}`, digest, 'Micromamba');
    await writeFile(target, bytes);
  }
  if (platform === 'linux') await chmod(target, 0o755);
  await stageMmseqs(output, platform);
}

stage().catch(error => { console.error(error); process.exitCode = 1; });
