const { spawn } = require('node:child_process');
const { createInterface } = require('node:readline');
const { downloadEstimate, pendingEsmProfiles } = require('./setup-estimate.cjs');
const { progressReporter, packageArchives, watchArchives, pipProgress } = require('./setup-progress.cjs');
const { appendFileSync } = require('node:fs');
const { access, mkdir, readFile, rename, statfs, writeFile, cp } = require('node:fs/promises');
const path = require('node:path');

const version = require('./package.json').version;
// Keep the managed dependencies and setup journal across compatible app updates.
const runtimeVersion = '0.1.0';
const windows = process.platform === 'win32';
const gib = 1024 ** 3;
const minimum = { cpu: 22 * gib, cuda: (windows ? 32 : 44) * gib };

function layout(root, mode, resources) {
  const environment = path.join(root, 'env', `${runtimeVersion}-${mode}`);
  const cache = path.join(root, 'cache');
  const temp = path.join(root, 'tmp');
  const core = path.join(root, 'app', version, 'vydra_core');
  const artifacts = path.join(root, 'artifacts', 'artifacts-v1');
  return {
    environment, cache, temp, core, artifacts,
    tools: path.join(resources, windows ? 'micromamba.exe' : 'micromamba'),
    python: windows ? path.join(environment, 'python.exe') : path.join(environment, 'bin', 'python'),
    engine: path.join(resources, 'vydra_core'),
    state: path.join(root, 'runs'),
    journal: path.join(root, 'app', runtimeVersion, `setup-${mode}.json`),
    marker: path.join(core, `.vydra-${mode}-ready`),
    env: {
      ...process.env,
      MAMBA_ROOT_PREFIX: path.join(cache, 'mamba'),
      PIP_CACHE_DIR: path.join(cache, 'pip'),
      HF_HOME: path.join(cache, 'huggingface'),
      HF_HUB_DOWNLOAD_TIMEOUT: '120',
      HF_HUB_ETAG_TIMEOUT: '60',
      HF_HUB_DISABLE_XET: '1',
      VYDRA_MMSEQS: path.join(resources, 'mmseqs', 'bin', windows ? 'mmseqs.exe' : 'mmseqs'),
      VYDRA_PROFILE_ROOT: path.join(root, 'profiles'),
      VYDRA_DESKTOP_BANKS: artifacts,
      VYDRA_PROSTT5_PATH: path.join(root, 'models', 'prostt5-07a6547'),
      VYDRA_DESKTOP_MODE: mode,
      TMPDIR: temp, TEMP: temp, TMP: temp,
      PYTHONNOUSERSITE: '1',
      PYTHONUTF8: '1',
      PYTHONUNBUFFERED: '1',
    },
  };
}

function packages(mode) {
  if (windows) return ['python=3.10', 'pip', 'numpy=1.26.4', 'faiss=1.14.3=*_cpu'];
  const common = ['python=3.10', 'pip', 'numpy=1.26.4'];
  return mode === 'cuda'
    ? [...common, 'pytorch-gpu=2.10.0=cuda129*', 'cuda-version=12.9', 'faiss=1.14.3=py310cuda129*']
    : [...common, 'pytorch-cpu=2.10.0', 'faiss=1.14.3=*_cpu'];
}

async function freeSpace(folder) {
  let ancestor = folder;
  while (true) {
    try {
      const { bsize, bavail } = await statfs(ancestor);
      return bsize * bavail;
    } catch (error) {
      if (error.code !== 'ENOENT' || ancestor === path.dirname(ancestor)) throw error;
      ancestor = path.dirname(ancestor);
    }
  }
}

async function writeAtomic(file, value) {
  const partial = `${file}.part`;
  await writeFile(partial, value);
  await rename(partial, file);
}

async function ready(paths) {
  try {
    if (await readFile(paths.marker, 'utf8') !== version) return false;
    await Promise.all([
      paths.python,
      path.join(paths.core, 'desktop_bootstrap.py'),
      path.join(paths.core, 'setup-assets.json'),
      path.join(paths.artifacts, 'Struct_prototype_bank.pt'),
      path.join(paths.artifacts, 'Non_Struct_prototype_bank.pt'),
      path.join(paths.env.VYDRA_PROSTT5_PATH, '.vydra-model-ready'),
      path.join(paths.env.VYDRA_PROSTT5_PATH, 'pytorch_model.bin'),
      paths.env.VYDRA_MMSEQS,
      path.join(paths.core, 'm4_reference', 'manifest.json'),
      path.join(paths.core, 'm4_reference', 'm4-reference.zip'),
    ].map(file => access(file)));
    return (await pendingEsmProfiles(paths.env.VYDRA_PROFILE_ROOT)).length === 0;
  } catch {
    return false;
  }
}

function run(command, args, options, log, signal, onLine, errorLog = log) {
  signal?.throwIfAborted();
  const child = spawn(command, args, {
    ...options, windowsHide: true, detached: !windows, stdio: ['ignore', 'pipe', 'pipe'],
  });
  function stop() {
    if (!child.pid) return;
    if (windows) {
      const killer = spawn('taskkill', ['/pid', String(child.pid), '/t', '/f'], { windowsHide: true, stdio: 'ignore' });
      killer.once('error', () => child.kill());
      return;
    }
    try { process.kill(-child.pid, 'SIGTERM'); }
    catch (error) { if (error.code !== 'ESRCH') child.kill(); }
  }
  signal?.addEventListener('abort', stop, { once: true });
  for (const pipe of [child.stdout, child.stderr]) {
    pipe.setEncoding('utf8');
    pipe.on('data', pipe === child.stdout ? log : errorLog);
    if (onLine) createInterface({ input: pipe, crlfDelay: Infinity }).on('line', onLine);
  }
  return new Promise((resolve, reject) => {
    child.once('error', reject);
    child.once('close', code => {
      signal?.removeEventListener('abort', stop);
      if (signal?.aborted) reject(signal.reason);
      else if (code === 0) resolve();
      else reject(new Error(`The process exited with code ${code}. See the installation log.`));
    });
  });
}

function pythonProcess(paths, args) {
  if (!windows) {
    return { command: paths.tools, args: ['run', '-p', paths.environment, paths.python, ...args], env: paths.env };
  }
  // Micromamba's Windows batch wrapper splits some paths containing spaces.
  // Start the managed interpreter directly with the environment's DLL paths.
  const env = { ...paths.env, CONDA_PREFIX: paths.environment };
  const originalPath = Object.keys(env).find(key => key.toLowerCase() === 'path');
  const directories = ['', 'Library/mingw-w64/bin', 'Library/usr/bin', 'Library/bin', 'Scripts', 'bin'];
  env[originalPath || 'PATH'] = [
    ...directories.map(directory => path.join(paths.environment, directory)), env[originalPath] || '',
  ].join(path.delimiter);
  return { command: paths.python, args, env };
}

async function prepare(root, mode, resources, log, { dependenciesOnly = false, signal, onProgress } = {}) {
  const paths = layout(root, mode, resources);
  const send = progressReporter(onProgress || (() => {}));
  const mark = (stage, phase, item) => send({ stage, phase, item });
  if (!dependenciesOnly && await ready(paths)) {
    for (const stage of ['dependencies', 'models', 'data']) mark(stage, 'done', 'Already prepared');
    return paths;
  }
  mark('dependencies', 'working', 'Checking disk space and device');
  if (!windows && mode === 'cuda' && !dependenciesOnly) {
    await run('nvidia-smi', ['--query-gpu=name,driver_version', '--format=csv,noheader'], {}, log, signal);
  }
  const available = await freeSpace(root);
  if (available < gib) throw new Error('At least 1 GiB of free disk space is required to continue.');
  const { journal } = paths;
  const previous = await readFile(journal, 'utf8').then(JSON.parse).catch(() => ({}));
  if (!dependenciesOnly && !previous.phase && available < minimum[mode]) {
    throw new Error(`Insufficient disk space. This mode may require ${minimum[mode] / gib} GiB for a fresh installation.`);
  }
  for (const folder of [paths.temp, paths.cache, paths.state, path.dirname(paths.core), path.dirname(journal)]) {
    await mkdir(folder, { recursive: true });
  }
  const logfile = path.join(root, 'setup.log');
  const progress = message => {
    try { appendFileSync(logfile, message, 'utf8'); }
    catch (error) { console.error('Could not write setup.log', error); }
    log(message);
  };
  const python = (args, onLine) => {
    const launch = pythonProcess(paths, args);
    return run(launch.command, launch.args, { env: launch.env }, progress, signal, onLine);
  };
  const pip = async args => {
    const report = pipProgress(event => send({ stage: 'dependencies', ...event }));
    await python(['-m', 'pip', 'install', '--retries', '6', '--timeout', '120', '--progress-bar', 'raw', ...args], report);
  };
  const hasPython = await access(paths.python).then(() => true).catch(() => false);
  if (!hasPython || !previous.phase || previous.phase === 'installing') {
    await writeAtomic(journal, JSON.stringify({ phase: 'installing' }));
    progress('Preparing the Vydra environment…\n');
    const solveEnv = mode === 'cuda' && !windows && dependenciesOnly
      ? { ...paths.env, CONDA_OVERRIDE_CUDA: '12.9' } : paths.env;
    const exists = await access(path.join(paths.environment, 'conda-meta', 'history')).then(() => true).catch(() => false);
    const args = ['--no-rc', exists ? 'install' : 'create', '-y', '--always-copy', '-p', paths.environment,
      '-c', 'conda-forge', '--override-channels', ...packages(mode)];
    let stopWatching = () => {};
    if (onProgress) {
      mark('dependencies', 'working', 'Resolving the environment and reading package metadata');
      let plan = '';
      try {
        await run(paths.tools, [...args, '--dry-run', '--json'], { env: solveEnv }, chunk => { plan += chunk; }, signal, undefined, progress);
        const archives = packageArchives(JSON.parse(plan), paths.env.MAMBA_ROOT_PREFIX);
        if (!archives.length) mark('dependencies', 'working', 'Preparing environment packages');
        stopWatching = await watchArchives(archives, event => send({ stage: 'dependencies', ...event }));
      } catch (error) {
        signal?.throwIfAborted();
        progress(`Environment download progress is unavailable: ${error.message}\n`);
      }
    }
    try {
      await run(paths.tools, args, { env: solveEnv }, progress, signal);
    } finally {
      stopWatching();
    }
    mark('dependencies', 'working', 'Resolving Python libraries');
    if (windows) {
      const index = mode === 'cuda' ? 'cu126' : 'cpu';
      await pip(['--index-url', `https://download.pytorch.org/whl/${index}`, 'torch==2.10.0']);
    }
    await pip(['-r', path.join(resources, 'requirements.txt')]);
    await writeAtomic(journal, JSON.stringify({ phase: 'dependencies' }));
  } else {
    mark('dependencies', 'working', 'Reusing the existing environment');
  }
  if (!dependenciesOnly && (await pendingEsmProfiles(paths.env.VYDRA_PROFILE_ROOT)).length) {
    mark('dependencies', 'working', 'Preparing the decompression library');
    await pip(['zstandard==0.25.0']);
  }
  await cp(paths.engine, paths.core, { recursive: true });
  await cp(path.join(resources, 'vydra.png'), path.join(paths.core, 'gui', 'vydra.png'));
  const bootstrap = path.join(paths.core, 'desktop_bootstrap.py');
  await cp(path.join(resources, 'desktop_bootstrap.py'), bootstrap);
  await cp(path.join(resources, 'setup-assets.json'), path.join(paths.core, 'setup-assets.json'));
  await python([bootstrap, dependenciesOnly ? 'imports' : 'prepare', mode], line => {
    const prefix = 'VYDRA_SETUP ';
    if (!line.startsWith(prefix)) return;
    try { send(JSON.parse(line.slice(prefix.length))); }
    catch (error) { console.warn('Invalid setup progress:', error.message); }
  });
  if (!dependenciesOnly) {
    await writeAtomic(paths.marker, version);
    await writeAtomic(journal, JSON.stringify({ phase: 'ready' }));
    mark('data', 'done', 'Vydra is ready');
  }
  return paths;
}

async function estimateSetup(root, mode, resources) {
  const [free, downloads] = await Promise.all([freeSpace(root), downloadEstimate(layout(root, mode, resources), mode)]);
  return { free, minimum: minimum[mode], ...downloads };
}

module.exports = { layout, minimum, ready, prepare, pythonProcess, writeAtomic, estimateSetup };
