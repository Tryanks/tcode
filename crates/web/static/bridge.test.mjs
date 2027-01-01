import { test } from 'node:test';
import assert from 'node:assert/strict';
import { packet, storageReply } from './bridge.mjs';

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
