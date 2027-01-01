export function storageReply(store, { type, key, value }) {
  try {
    if (key !== 'tcode.preferences' && key !== 'tcode.last_machine' && !key.startsWith('tcode.outbox.')) {
      throw new Error('Unsupported storage key');
    }
    if (type === 'read') return { Ok: store.getItem(key) };
    if (type !== 'write') throw new Error('Unsupported storage operation');
    if (value === null) store.removeItem(key);
    else store.setItem(key, value);
    return { Ok: null };
  } catch (error) {
    return { Err: String(error) };
  }
}

const text = new TextEncoder();
const decoder = new TextDecoder();

export function packet(kind, id, bytes) {
  const buffer = new Uint8Array(5 + bytes.byteLength);
  buffer[0] = kind;
  new DataView(buffer.buffer).setUint32(1, id, true);
  buffer.set(bytes, 5);
  return buffer;
}

function httpUrl(value) {
  const url = new URL(value);
  if (!['http:', 'https:'].includes(url.protocol)) throw new Error('Unsupported URL');
  return url;
}

async function deliver(signal, send, bytes) {
  while (!signal.aborted && !send(bytes)) await new Promise(resolve => setTimeout(resolve, 16));
}

async function image({ id, url }, signal, send) {
  const response = await fetch(httpUrl(url), { credentials: 'omit', referrerPolicy: 'no-referrer', signal });
  if (!response.ok || !response.body) throw new Error('HTTP ' + response.status);
  let received = 0;
  const reader = response.body.getReader();
  for (;;) {
    const { value, done } = await reader.read();
    if (done) break;
    received += value.length;
    if (received > 128 * 1024 * 1024) {
      await reader.cancel();
      throw new Error('Image too large');
    }
    for (let i = 0; i < value.length; i += 65536) {
      await deliver(signal, send, packet(1, id, value.subarray(i, i + 65536)));
      if (signal.aborted) return;
    }
  }
  await deliver(signal, send, packet(2, id, new Uint8Array()));
}

async function microphone(id, signal, send) {
  if (!navigator.mediaDevices?.getUserMedia || !globalThis.AudioContext || !globalThis.AudioWorkletNode) {
    throw new Error('Unsupported');
  }
  const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
  let context;
  let node;
  const stop = () => {
    for (const track of stream.getTracks()) track.stop();
    node?.port.close();
    context?.close().catch(() => {});
  };
  if (signal.aborted) return stop();
  signal.addEventListener('abort', stop, { once: true });
  try {
    context = new AudioContext();
    await context.resume();
    await context.audioWorklet.addModule(new URL('./microphone.js', import.meta.url));
    if (signal.aborted) return;
    node = new AudioWorkletNode(context, 'tcode-microphone');
    const rate = new Uint8Array(4);
    new DataView(rate.buffer).setUint32(0, context.sampleRate, true);
    await deliver(signal, send, packet(4, id, rate));
    if (signal.aborted) return;
    await new Promise((resolve, reject) => {
      signal.addEventListener('abort', resolve, { once: true });
      node.port.onmessage = event => {
        if (!signal.aborted && !send(packet(5, id, new Uint8Array(event.data.buffer)))) {
          reject(new Error('Microphone buffer full'));
        }
      };
      node.onprocessorerror = () => reject(new Error('Microphone processor stopped'));
      for (const track of stream.getTracks()) {
        if (track.readyState === 'ended') return reject(new Error('NotFoundError'));
        track.addEventListener('ended', () => reject(new Error('NotFoundError')), { once: true });
      }
      context.createMediaStreamSource(stream).connect(node);
      node.connect(context.destination);
    });
  } finally {
    if (!signal.aborted) {
      signal.removeEventListener('abort', stop);
      stop();
    }
  }
}

export function attachBridge(host, socket, saveNavigation) {
  const active = new Map();
  const notices = new Map();
  let post;
  let bell;
  const send = data => post(data);
  host.addEventListener('fuju:connected', event => { post = event.detail.send; });
  const stop = id => {
    active.get(id)?.abort();
    active.delete(id);
  };
  async function transfer(request) {
    const { type, id } = request;
    const controller = new AbortController();
    const { signal } = controller;
    active.set(id, controller);
    try {
      if (type === 'image') await image(request, signal, send);
      else await microphone(id, signal, send);
    } catch (error) {
      const audio = type === 'microphone';
      const message = audio && error.name && error.name !== 'Error' ? error.name : error.message ?? String(error);
      const reason = text.encode(message.slice(0, 16384));
      await deliver(signal, send, packet(audio ? 6 : 3, id, reason));
    } finally {
      active.delete(id);
    }
  }
  socket.addEventListener('close', () => {
    for (const id of active.keys()) stop(id);
    for (const notice of notices.values()) notice.close();
    bell?.close();
  });
  host.addEventListener('fuju:message', async event => {
    const request = JSON.parse(decoder.decode(event.detail));
    const { type, id, tag } = request;
    try {
      switch (type) {
        case 'image':
        case 'microphone': await transfer(request); break;
        case 'navigation': saveNavigation(request.value); break;
        case 'cancel': stop(id); break;
        case 'open': window.open(httpUrl(request.url), '_blank', 'noopener,noreferrer'); break;
        case 'haptic': navigator.vibrate?.(10); break;
        case 'notify': {
          if (globalThis.Notification?.permission !== 'granted') return;
          notices.get(tag)?.close();
          const notice = new Notification(request.title, { tag, body: request.body });
          notices.set(tag, notice);
          notice.onclick = () => {
            window.focus();
            send(packet(7, 0, text.encode(tag)));
            notice.close();
          };
          notice.onclose = () => { if (notices.get(tag) === notice) notices.delete(tag); };
          break;
        }
        case 'withdraw': notices.get(tag)?.close(); break;
        case 'bell': {
          bell ??= new AudioContext();
          const tone = bell.createOscillator();
          const gain = bell.createGain();
          gain.gain.setValueAtTime(0.1, bell.currentTime);
          gain.gain.exponentialRampToValueAtTime(0.001, bell.currentTime + 0.12);
          tone.connect(gain).connect(bell.destination);
          tone.start();
          tone.stop(bell.currentTime + 0.12);
          break;
        }
      }
    } catch (error) {
      console.warn('Browser action failed', error);
    }
  });
}
