const { execFile, spawn } = require('node:child_process');
const { access, mkdtemp, realpath, rm } = require('node:fs/promises');
const { tmpdir } = require('node:os');
const path = require('node:path');
const { setTimeout: sleep } = require('node:timers/promises');
const { promisify } = require('node:util');

async function evaluate(target, expression) {
  const socket = new WebSocket(target);
  try {
    return await new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error('The setup window did not answer.')), 5_000);
      socket.addEventListener('open', () => socket.send(JSON.stringify({ id: 1, method: 'Runtime.evaluate',
        params: { expression, returnByValue: true } })), { once: true });
      socket.addEventListener('message', event => {
        const message = JSON.parse(event.data);
        if (message.id === 1) {
          clearTimeout(timer);
          if (message.error) reject(new Error(message.error.message));
          else resolve(message.result.result.value);
        }
      });
    });
  } finally {
    socket.close();
  }
}

async function smoke() {
  const executable = process.argv[2];
  if (!executable) throw new Error('Pass the installed Vydra executable.');
  const resources = path.join(path.dirname(await realpath(executable)), 'resources', 'resources');
  const tools = process.platform === 'win32' ? 'micromamba.exe' : 'micromamba';
  await Promise.all([tools, 'requirements.txt', 'desktop_bootstrap.py', 'setup-assets.json', 'micromamba-LICENSE.txt', 'vydra.png',
    path.join('vydra_core', 'gui', 'index.html'), path.join('vydra_core', 'm4_reference', 'manifest.json'),
    path.join('vydra_core', 'm4_reference', 'm4-reference.zip')].map(file => access(path.join(resources, file))));
  const mmseqs = path.join(resources, 'mmseqs', 'bin', process.platform === 'win32' ? 'mmseqs.exe' : 'mmseqs');
  const { stdout } = await promisify(execFile)(mmseqs, ['version'], { timeout: 30_000, windowsHide: true });
  if (!stdout.trim()) throw new Error('The installed MMseqs2 executable did not report its version.');
  console.log(`Installed MMseqs2 version ${stdout.trim()}`);
  const isolated = await mkdtemp(path.join(tmpdir(), 'vydra-window-'));
  const args = ['--setup', '--disable-gpu', '--remote-debugging-port=0', `--user-data-dir=${isolated}`];
  const child = spawn(executable, args,
    { stdio: ['ignore', 'ignore', 'pipe'], windowsHide: true });
  let stderr = '';
  let failure;
  child.once('error', error => { failure = error; });
  child.stderr.on('data', chunk => { stderr = (stderr + chunk).slice(-10_000); });
  const closed = new Promise(resolve => child.once('close', resolve));
  try {
    for (let attempt = 0; attempt < 80; attempt += 1) {
      if (failure) throw failure;
      if (child.exitCode !== null) throw new Error(`Vydra exited: ${stderr}`);
      const port = /DevTools listening on ws:\/\/127\.0\.0\.1:(\d+)/u.exec(stderr)?.[1];
      if (port) {
        const pages = await fetch(`http://127.0.0.1:${port}/json/list`).then(response => response.json());
        const page = pages.find(target => target.url.endsWith('/setup.html'));
        if (page) {
          const checks = await evaluate(page.webSocketDebuggerUrl, `({
            title: document.querySelector('#setup-heading')?.textContent,
            brand: document.querySelector('.brand-mark img')?.naturalWidth,
            stages: Array.from(document.querySelectorAll('[data-stage]')).map(stage => stage.querySelector('.stage-name').textContent).join(','),
            folder: document.querySelector('#folder')?.value,
            devices: Array.from(document.querySelectorAll('[name=mode]')).map(element => element.value),
            total: document.querySelector('#download-total')?.textContent,
            models: Array.from(document.querySelectorAll('[data-model]')).map(row => [row.dataset.model, row.cells[1].textContent]),
            error: document.querySelector('#status')?.textContent
          })`);
          if (checks?.error) throw new Error(checks.error);
          const hasModelSizes = checks?.models?.map(([id]) => id).join(',') === 'prostt5,esm2-8m,esm2-35m,esm2-150m'
            && checks.models.every(([, size]) => size.startsWith('≈'));
          if (hasModelSizes && checks?.folder && checks.title === 'Choose your device and location' && checks.brand > 0 && checks.total?.endsWith(' GB') && checks.stages === 'Dependencies,Models,Data' && checks.devices.join(',') === 'cuda,cpu') {
            console.log('Packaged setup window opened with a default folder and both device choices.');
            return;
          }
        }
      }
      await sleep(250);
    }
    throw new Error(`The setup window did not initialize: ${stderr}`);
  } finally {
    child.kill();
    await closed;
    await rm(isolated, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 });
  }
}

smoke().catch(error => { console.error(error); process.exitCode = 1; });
