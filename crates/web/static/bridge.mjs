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

async function image({ id, url }, signal, send) {
  const response = await fetch(httpUrl(url), { credentials: 'omit', referrerPolicy: 'no-referrer', signal });
  if (!response.ok || !response.body) throw new Error('HTTP ' + response.status);
  let received = 0;
  const reader = response.body.getReader();
  for (;;) {
    const { value, done } = await reader.read();
    if (done) break;
    received += value.length;
    if (received > 128 * 1024 * 1024) throw new Error('Image too large');
    for (let i = 0; i < value.length; i += 65536) {
      const part = packet(1, id, value.subarray(i, i + 65536));
      while (!signal.aborted && !send(part)) await new Promise(resolve => setTimeout(resolve, 16));
      if (signal.aborted) return;
    }
  }
  send(packet(2, id, new Uint8Array()));
}

async function microphone(id, signal, send) {
  if (!navigator.mediaDevices?.getUserMedia || !globalThis.AudioContext || !globalThis.AudioWorkletNode) {
    throw new Error('Unsupported');
  }
  const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
  let context;
  const stop = () => {
    for (const track of stream.getTracks()) track.stop();
    context?.close().catch(() => {});
  };
  if (signal.aborted) return stop();
  signal.addEventListener('abort', stop, { once: true });
  context = new AudioContext();
  await context.resume();
  await context.audioWorklet.addModule(new URL('./microphone.js', import.meta.url));
  if (signal.aborted) return;
  const node = new AudioWorkletNode(context, 'tcode-microphone');
  const rate = new Uint8Array(4);
  new DataView(rate.buffer).setUint32(0, context.sampleRate, true);
  send(packet(4, id, rate));
  node.port.onmessage = event => {
    if (!signal.aborted) send(packet(5, id, new Uint8Array(event.data.buffer)));
  };
  for (const track of stream.getTracks()) {
    track.addEventListener('ended', () => send(packet(6, id, text.encode('NotFoundError'))));
  }
  context.createMediaStreamSource(stream).connect(node);
  node.connect(context.destination);
}

export function attachBridge(host, socket) {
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
        case 'microphone': {
          const controller = new AbortController();
          active.set(id, controller);
          if (type === 'image') {
            await image(request, controller.signal, send);
            active.delete(id);
          } else {
            await microphone(id, controller.signal, send);
          }
          break;
        }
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
      if (id !== undefined) {
        if (!active.has(id)) return;
        stop(id);
        if (type === 'microphone') send(packet(6, id, text.encode(error.name === 'Error' ? error.message : error.name)));
        else send(packet(3, id, text.encode(String(error))));
      } else {
        console.warn('Browser action failed', error);
      }
    }
  });
}
