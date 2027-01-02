import { test } from 'node:test';
import assert from 'node:assert/strict';
import { attachBridge, packet, storageReply } from './bridge.mjs';

test('the page acknowledges durable edits and reports storage failure', () => {
  const data = new Map();
  const storage = {
    getItem: key => data.get(key) ?? null,
    setItem: (key, value) => {
      if (value === 'too large') throw new Error('quota exceeded');
      data.set(key, value);
    },
    removeItem: key => data.delete(key),
  };
  for (const key of ['tcode.preferences', 'tcode.last_machine', 'tcode.outbox.local', 'tcode.outbox.id.unreadable']) {
    const write = value => storageReply(storage, { type: 'write', key, value });
    const read = () => storageReply(storage, { type: 'read', key });
    assert.deepEqual(write('saved'), { Ok: null });
    assert.match(write('too large').Err, /quota exceeded/);
    assert.deepEqual(read(), { Ok: 'saved' });
    assert.deepEqual(write(null), { Ok: null });
    assert.deepEqual(read(), { Ok: null });
  }
  for (const key of ['tcode.hosts', 'tcode.device_id', 'tcode.last_host', 'unrelated']) {
    assert.ok(storageReply(storage, { type: 'read', key }).Err);
    assert.ok(storageReply(storage, { type: 'write', key, value: 'new' }).Err);
  }
  assert.equal(data.size, 0);
});

test('a browser transfer sends only the requested bytes with its request id', () => {
  const bytes = new Uint8Array([1, 2, 3, 4]);
  assert.deepEqual(packet(1, 0xfedcba98, bytes.subarray(1, 3)), new Uint8Array([1, 0x98, 0xba, 0xdc, 0xfe, 2, 3]));
});

function connect(t, send) {
  const host = new EventTarget();
  const socket = new EventTarget();
  attachBridge(host, socket);
  t.after(() => socket.dispatchEvent(new Event('close')));
  host.dispatchEvent(new CustomEvent('fuju:connected', { detail: { send } }));
  return request => {
    const detail = new TextEncoder().encode(JSON.stringify(request));
    host.dispatchEvent(new CustomEvent('fuju:message', { detail }));
  };
}

test('a busy socket still delivers the end of an image and a failed transfer', async t => {
  const sent = [];
  const busy = new Set([2, 3]);
  const image = Promise.withResolvers();
  const failure = Promise.withResolvers();
  const request = connect(t, bytes => {
    if (busy.delete(bytes[0])) return false;
    sent.push(bytes);
    if (bytes[0] === 2) image.resolve();
    if (bytes[0] === 3) failure.resolve();
    return true;
  });
  t.mock.method(globalThis, 'fetch', async url =>
    url.pathname === '/icon' ? new Response(new Uint8Array([8, 9])) : new Response(null, { status: 404 }));
  request({ type: 'image', id: 1, url: 'https://images.example/icon' });
  request({ type: 'image', id: 2, url: 'https://images.example/missing' });
  await Promise.all([image.promise, failure.promise]);
  assert.deepEqual(sent.map(bytes => [bytes[0], bytes[1]]).sort(), [[1, 1], [2, 1], [3, 2]]);
  assert.deepEqual(sent.find(bytes => bytes[0] === 1).slice(5), new Uint8Array([8, 9]));
  assert.match(new TextDecoder().decode(sent.find(bytes => bytes[0] === 3).slice(5)), /404/);
});

test('an image can still be cancelled while its completion is queued', async t => {
  const blocked = Promise.withResolvers();
  const request = connect(t, bytes => {
    if (bytes[0] !== 2) return true;
    blocked.resolve();
    return false;
  });
  let signal;
  t.mock.method(globalThis, 'fetch', async (_, options) => {
    signal = options.signal;
    return new Response(new Uint8Array([8]));
  });
  request({ type: 'image', id: 3, url: 'https://images.example/icon' });
  await blocked.promise;
  await new Promise(setImmediate);
  request({ type: 'cancel', id: 3 });
  assert.ok(signal.aborted);
});
