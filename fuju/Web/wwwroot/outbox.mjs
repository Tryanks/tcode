let database;

function open() {
  if (!database) database = new Promise((resolve, reject) => {
    const request = indexedDB.open('tcode.outbox', 1);
    request.onupgradeneeded = () => request.result.createObjectStore('machines');
    request.onsuccess = () => {
      request.result.onversionchange = () => { request.result.close(); database = undefined; };
      resolve(request.result);
    };
    request.onerror = () => { database = undefined; reject(request.error); };
  });
  return database;
}

export async function editOutbox(machine, policy, { op, key, command }) {
  if (op === 'put' && (!policy || policy.transient.includes(command.type) || policy.secret.includes(command.type)))
    return '{"saved":false}';
  const db = await open();
  return new Promise((resolve, reject) => {
    let response, failure, legacy;
    const tx = db.transaction('machines', 'readwrite');
    const store = tx.objectStore('machines');
    const get = store.get(machine);
    const storageKey = 'tcode.outbox.' + machine;
    get.onsuccess = () => {
      try {
        let entries = get.result;
        if (entries === undefined) {
          legacy = localStorage.getItem(storageKey);
          entries = JSON.parse(legacy ?? '[]');
          if (!Array.isArray(entries)) throw Error('Invalid saved machine outbox.');
        }
        if (op === 'list') response = {entries};
        else if (op === 'retire') {
          entries = entries.filter(entry => entry.key !== key);
          response = {};
        } else if (op === 'put') {
          if (!entries.some(entry => entry.key === key)) entries.push({key, command});
          if (entries.length > policy.max_items ||
              new TextEncoder().encode(JSON.stringify(entries)).length > policy.max_bytes)
            throw Error('The machine outbox is full.');
          response = {saved:true};
        } else throw Error('Invalid outbox operation.');
        if (op !== 'list' || legacy !== undefined && legacy !== null) store.put(entries, machine);
      } catch (error) { failure = error; tx.abort(); }
    };
    tx.oncomplete = () => {
      if (legacy != null && localStorage.getItem(storageKey) === legacy) localStorage.removeItem(storageKey);
      resolve(JSON.stringify(response));
    };
    tx.onabort = () => reject(failure ?? tx.error ?? Error('Machine outbox transaction aborted.'));
  });
}
