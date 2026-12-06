const { createHash } = require('node:crypto');
const { access, readFile, stat } = require('node:fs/promises');
const path = require('node:path');
const assets = require('./setup-assets.json');

// Approximate compressed environment sizes. Package resolution can change the total.
const dependencyDownload = {
  linux: { cpu: 650e6, cuda: 4.3e9 },
  win32: { cpu: 450e6, cuda: 3.7e9 },
};
const zstandardDownload = 6e6;

const exists = file => access(file).then(() => true, () => false);
const sumBytes = sizes => sizes.reduce((sum, bytes) => sum + bytes, 0);
const packageBytes = files => sumBytes(files.map(([bytes]) => bytes));

async function missingBytes(file, expected, partial) {
  const size = async name => (await stat(name).catch(error => {
    if (error.code === 'ENOENT' || error.code === 'ENOTDIR') return null;
    throw error;
  }))?.size ?? 0;
  if (await size(file) === expected) return 0;
  const saved = await size(partial);
  return saved <= expected ? expected - saved : expected;
}

async function esmProfileReady(root, profile) {
  const directory = path.join(root, profile);
  async function manifestReady(filename) {
    const manifest = await readFile(path.join(directory, filename), 'utf8').then(JSON.parse);
    const files = Object.keys(manifest.files ?? {});
    return manifest.schema === 1 && manifest.profile === profile && files.length > 0
      && (await Promise.all(files.map(file => {
        const target = path.resolve(directory, file);
        return target.startsWith(directory + path.sep) && exists(target);
      }))).every(Boolean);
  }
  try {
    const manifest = await readFile(path.join(directory, 'manifest.json'), 'utf8').then(JSON.parse);
    return await manifestReady('manifest.json')
      && (!manifest.prototypes_from_train || await manifestReady('train_manifest.json'));
  } catch {
    return false;
  }
}

async function pendingEsmProfiles(root) {
  const inventory = await Promise.all(Object.keys(assets.esmProfiles).map(async profile => [
    profile, await esmProfileReady(root, profile),
  ]));
  return inventory.filter(([, ready]) => !ready).map(([profile]) => profile);
}

async function downloadEstimate(paths, mode, platform = process.platform) {
  const model = paths.env.VYDRA_PROSTT5_PATH;
  const downloads = path.join(paths.cache, 'profile-downloads');
  const [environmentReady, zstandardReady, pending] = await Promise.all([
    Promise.all([exists(paths.python), readFile(paths.journal, 'utf8').then(JSON.parse).catch(() => ({}))])
      .then(([python, state]) => python && ['dependencies', 'ready'].includes(state.phase)),
    exists(path.join(paths.environment, ...(platform === 'win32' ? ['Lib'] : ['lib', 'python3.10']), 'site-packages', 'zstandard')),
    pendingEsmProfiles(paths.env.VYDRA_PROFILE_ROOT),
  ]);

  const dependencies = (environmentReady ? 0 : dependencyDownload[platform === 'win32' ? 'win32' : 'linux'][mode])
    + (zstandardReady || !pending.length ? 0 : zstandardDownload);
  const prostt5Files = Object.entries(assets.prostt5).map(([name, [bytes, digest]]) => {
    const fingerprint = createHash('sha1').update(name).digest('base64').replace(/\+/gu, '-').replace(/\//gu, '_');
    const partial = path.join(model, '.cache', 'huggingface', 'download', `${fingerprint}.${digest}.incomplete`);
    return missingBytes(path.join(model, name), bytes, partial);
  });
  const profiles = await Promise.all([
    Promise.all(prostt5Files).then(sizes => ['prostt5', {
      bytes: packageBytes(Object.values(assets.prostt5)), remaining: sumBytes(sizes),
    }]),
    ...Object.entries(assets.esmProfiles).map(async ([profile, { parts }]) => {
      const sizes = pending.includes(profile) ? await Promise.all(parts.map(([bytes], index) => {
        const file = path.join(downloads, `${profile}.tar.zst.part-${String(index).padStart(2, '0')}`);
        return missingBytes(file, bytes, file + '.part');
      })) : [];
      return [profile, { bytes: packageBytes(parts), remaining: sumBytes(sizes) }];
    }),
  ]);
  const models = sumBytes(profiles.map(([, model]) => model.remaining));
  const banks = Object.entries(assets.referenceBanks).map(([name, bytes]) => {
    const file = path.join(paths.artifacts, name);
    return missingBytes(file, bytes, file + '.part');
  });
  const data = sumBytes(await Promise.all(banks));
  return { stages: { dependencies, models, data }, models: Object.fromEntries(profiles) };
}

module.exports = { downloadEstimate, pendingEsmProfiles };
