import { authorizeBrowser, deviceIdentity, forgetDevice } from './auth.mjs';
import { attachBridge, storageReply } from './bridge.mjs';

const host = document.getElementById('fuju');
const crash = document.getElementById('crash');
document.getElementById('crash-reload').addEventListener('click', () => location.reload());

function failed(error) {
  if (!crash.hidden) return;
  document.getElementById('crash-detail').textContent = String(error);
  crash.hidden = false;
}

function browserDevice(ua) {
  const name = /Edg\//.test(ua) ? 'Edge'
    : /Firefox\/|FxiOS\//.test(ua) ? 'Firefox'
    : /Chrome\/|CriOS\//.test(ua) ? 'Chrome'
    : /Safari\//.test(ua) ? 'Safari' : 'WebKit';
  const platform = /iPhone|iPad/.test(ua) ? 'iOS'
    : /Android/.test(ua) ? 'Android'
    : /Mac OS X/.test(ua) ? 'macOS'
    : /Windows/.test(ua) ? 'Windows'
    : /Linux/.test(ua) ? 'Linux' : null;
  return { name, platform };
}

function authenticatePage(socket, token, device) {
  return new Promise((resolve, reject) => {
    const closed = () => reject(new Error('The host closed the connection during sign-in.'));
    socket.addEventListener('close', closed, { once: true });
    socket.addEventListener('open', () => socket.send(JSON.stringify({ type: 'page', token, device })), { once: true });
    socket.addEventListener('message', event => {
      socket.removeEventListener('close', closed);
      try { resolve(JSON.parse(event.data)); } catch (error) { reject(error); }
    }, { once: true });
  });
}

async function start() {
  const saved = await authorizeBrowser();
  const { device_id } = deviceIdentity(localStorage);
  const device = browserDevice(navigator.userAgent);
  const url = new URL('ws', location.href);
  url.protocol = location.protocol === 'https:' ? 'wss:' : 'ws:';
  const socket = new WebSocket(url);
  socket.binaryType = 'arraybuffer';
  try {
    const reply = await authenticatePage(socket, saved.token, device);
    if (reply.type === 'hello_rejected') {
      forgetDevice(localStorage, saved);
      location.reload();
      return;
    }
    if (reply.type !== 'hello_ok' || reply.host_id !== saved.host_id) throw new Error('Unexpected response from the host.');
    socket.addEventListener('message', event => {
      if (typeof event.data !== 'string') return;
      const { id, storage, type } = JSON.parse(event.data);
      if (type === 'hello_rejected') {
        forgetDevice(localStorage, saved);
        location.reload();
        return;
      }
      socket.send(JSON.stringify({ id, result: storageReply(localStorage, storage) }));
    });
    const place = history.state?.tcode;
    socket.send(JSON.stringify({
      navigation: place?.host === reply.host_id && place.device === device_id ? place.navigation : null,
      device_id, device_name: device.name, platform: device.platform, host_id: reply.host_id,
      language: navigator.language, secure: window.isSecureContext, coarse: matchMedia("(pointer: coarse)").matches,
      preferences: localStorage.getItem('tcode.preferences'),
      last_machine: localStorage.getItem('tcode.last_machine'),
    }));
    for (const name of ['mousedown', 'mouseup', 'auxclick']) {
      host.addEventListener(name, event => {
        if (event.button === 1) event.preventDefault();
      }, true);
    }
    host.addEventListener('fuju:first-frame', () => { document.body.dataset.tcodeReady = 'true'; });
    host.fujuDeferredFonts = new Set(['Noto Sans SC', 'Noto Sans JP', 'Tcode Terminal Symbols']);
    host.fujuSocket = socket;
    attachBridge(host, socket, navigation => {
      const tcode = { host: reply.host_id, device: device_id, navigation };
      history.replaceState({ ...history.state, tcode }, '');
    });
    await import('./fuju_remote.js');
    if (socket.readyState !== WebSocket.OPEN) throw new Error('The host closed the connection during startup.');
  } catch (error) {
    socket.close();
    throw error;
  }
}

start().catch(failed);
