const preferenceKey = 'tcode.preferences';
const pending = new Map();

function apply(root, path, value) {
  let node = root;
  for (const key of path.slice(0, -1)) {
    if (!Object.hasOwn(node, key) || node[key] == null)
      Object.defineProperty(node, key, {value: {}, configurable: true, enumerable: true, writable: true});
    node = node[key];
    if (typeof node !== 'object' || Array.isArray(node)) throw Error('Invalid stored preferences.');
  }
  if (value == null) delete node[path.at(-1)];
  else Object.defineProperty(node, path.at(-1), {value, configurable: true, enumerable: true, writable: true});
}

function read() {
  const root = JSON.parse(localStorage.getItem(preferenceKey) ?? '{}');
  if (!root || typeof root !== 'object' || Array.isArray(root)) throw Error('Invalid stored preferences.');
  return root;
}

export const devicePreferences = {
  lastMachine: () => localStorage.getItem('tcode.last_host'),
  preferences() {
    const root = read();
    for (const {path, value} of pending.values()) apply(root, path, value);
    return JSON.stringify(root);
  },
  patchPreference(pathJson, valueJson) {
    const patch = {path: JSON.parse(pathJson), value: JSON.parse(valueJson)};
    if (patch.path.length === 1 && patch.path[0] === 'last_host_id') {
      if (patch.value) localStorage.setItem('tcode.last_host', patch.value);
      else localStorage.removeItem('tcode.last_host');
      return;
    }
    pending.set(pathJson, patch);
    const write = () => {
      if (pending.get(pathJson) !== patch) return;
      const root = read();
      apply(root, patch.path, patch.value);
      localStorage.setItem(preferenceKey, JSON.stringify(root));
      pending.delete(pathJson);
    };
    if (navigator.locks) navigator.locks.request(preferenceKey, write).catch(console.error);
    else write();
  }
};
