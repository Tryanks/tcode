// Adapted for Fuju.rs, including field input, focus and accessibility placement.
// The page side of Tryanks.Fuju.Web that applies frames and reports input: the same code in a WebAssembly page and
// in a page served by a desktop application. Written as an Emscripten JavaScript library so that the wasm build links it;
// a page that loads it as a plain script defines addToLibrary first.

addToLibrary({
  $FujuDomWeb: {
    // What the page reports to the application through, set by the page's adapter before anything else runs: the
    // WebAssembly module's callbacks (fuju_domweb.lib.js) or a socket to the desktop application that serves the page
    // (fuju_remote.js). call(slot, ...numbers) runs the callback numbered `slot`; the text or bytes a callback reads are
    // staged first with writeStrings or writeBytes, which return false when they cannot be.
    port: null,
    busy: 0,
    queue: [],
    flushScheduled: false,
    windows: new Map(),
    popups: new Map(),
    fields: new Map(),
    fieldStyleEl: null,
    fieldStyleRules: new Map(),
    applyingFrame: false,
    pendingReads: null,
    pasted: null,
    pastedFiles: null,
    pasteKey: false,
    pendingCopy: null,
    pendingCopyHtml: null,
    keyDispatching: false,
    keyKeepsDefault: false,
    host: null,
    firstFrameReported: false,
    uriFrame: null,
    safeAreaProbe: null,
    nextGradId: 1,
    nextClipId: 0,
    frameLog: null,

    // Bound the language list the page can send with the handshake (BrowserLocale.Read).
    locale() {
      const settings = new Intl.DateTimeFormat(undefined, { hour: 'numeric' }).resolvedOptions();
      const languages = navigator.languages?.length ? navigator.languages : [navigator.language];
      return [settings.locale, settings.hour12 ? 12 : 24, ...languages.slice(0, 32)].join(',');
    },

    // Must match Browser.Callbacks in Interop/Browser.cs.
    FRAME: 0,
    RESIZE: 1,
    POINTER: 2,
    WHEEL: 3,
    KEY: 4,
    TEXT: 5,
    FOCUS: 6,
    CLIPBOARD: 7,
    POSTED: 8,
    SCRATCH: 9,
    APPEARANCE: 10,
    FETCH: 11,
    IMAGE: 12,
    CLOSE_REQUESTED: 13,
    SAFE_AREA: 14,
    ACCESSIBILITY: 15,
    STATE: 16,
    FILE: 17,
    FONT: 18,
    TEXT_FIELD: 19,
    PINCH: 20,
    DROP: 21,

    // Must match FrameOp in Presentation/FrameOp.cs.
    OP_RESET: 1,
    OP_FRAME_CLEAR: 2,
    OP_BEGIN_NODE: 3,
    OP_END_NODE: 4,
    OP_RETAIN_NODE: 5,
    OP_DROP_NODE: 6,
    OP_FILL_QUAD: 7,
    OP_DRAW_SHADOW: 8,
    OP_DRAW_UNDERLINE: 9,
    OP_PUSH_CLIP: 10,
    OP_POP_CLIP: 11,
    OP_PUSH_LAYER: 12,
    OP_POP_LAYER: 13,
    OP_PUSH_TRANSFORM: 14,
    OP_POP_TRANSFORM: 15,
    OP_DRAW_GLYPH_SPAN: 16,
    OP_DRAW_GLYPH_IMAGE: 17,
    OP_DEFINE_GLYPH_IMAGE: 18,
    OP_DRAW_PATH: 19,
    OP_DRAW_IMAGE: 20,
    OP_RELEASE_BITMAP: 21,
    OP_PLACE_TEXT_FIELD: 22,
    OP_RELEASE_GLYPH_IMAGE: 23,
    OP_KEEP_NODE: 24,
    OP_PUSH_CLIP_PATH: 25,
    OP_DRAW_GRADIENT_GLYPH_IMAGE: 26,
    OP_PUSH_FADE_CLIP: 27,

    call(slot, ...args) {
      return FujuDomWeb.port.call(slot, ...args);
    },

    writeStrings(...strings) {
      return FujuDomWeb.port.writeStrings(strings);
    },

    writeBytes(bytes) {
      return FujuDomWeb.port.writeBytes(bytes);
    },

    deliver(fn) {
      if (FujuDomWeb.busy > 0) {
        FujuDomWeb.queue.push(fn);
        FujuDomWeb.scheduleFlush();
        return undefined;
      }
      FujuDomWeb.busy++;
      try {
        return fn();
      } finally {
        FujuDomWeb.busy--;
        if (FujuDomWeb.busy === 0 && FujuDomWeb.queue.length > 0) FujuDomWeb.scheduleFlush();
      }
    },

    scheduleFlush() {
      if (FujuDomWeb.flushScheduled) return;
      FujuDomWeb.flushScheduled = true;
      queueMicrotask(() => {
        FujuDomWeb.flushScheduled = false;
        while (FujuDomWeb.queue.length > 0 && FujuDomWeb.busy === 0) FujuDomWeb.deliver(FujuDomWeb.queue.shift());
      });
    },

    guard(fn) {
      FujuDomWeb.busy++;
      try {
        return fn();
      } finally {
        FujuDomWeb.busy--;
        if (FujuDomWeb.busy === 0 && FujuDomWeb.queue.length > 0) FujuDomWeb.scheduleFlush();
      }
    },

    sniffImageMime(bytes) {
      if (bytes.length >= 3 && bytes[0] === 0xff && bytes[1] === 0xd8 && bytes[2] === 0xff) return 'image/jpeg';
      if (bytes.length >= 8 && bytes[0] === 0x89 && bytes[1] === 0x50 && bytes[2] === 0x4e && bytes[3] === 0x47) return 'image/png';
      if (bytes.length >= 6 && bytes[0] === 0x47 && bytes[1] === 0x49 && bytes[2] === 0x46 && bytes[3] === 0x38) return 'image/gif';
      if (bytes.length >= 12 && bytes[0] === 0x52 && bytes[1] === 0x49 && bytes[2] === 0x46 && bytes[3] === 0x46
          && bytes[8] === 0x57 && bytes[9] === 0x45 && bytes[10] === 0x42 && bytes[11] === 0x50) return 'image/webp';
      if (bytes.length >= 12 && bytes[4] === 0x66 && bytes[5] === 0x74 && bytes[6] === 0x79 && bytes[7] === 0x70) {
        const brand = String.fromCharCode(bytes[8], bytes[9], bytes[10], bytes[11]);
        if (brand === 'avif' || brand === 'avis') return 'image/avif';
      }
      if (bytes.length >= 2 && bytes[0] === 0x42 && bytes[1] === 0x4d) return 'image/bmp';
      if (bytes.length >= 4 && bytes[0] === 0x00 && bytes[1] === 0x00 && (bytes[2] === 0x01 || bytes[2] === 0x02) && bytes[3] === 0x00) return 'image/x-icon';
      return '';
    },

    imageCoverSize(w, h, desiredW, desiredH) {
      if (w <= 0 || h <= 0) return [1, 1];
      if (desiredW <= 0 && desiredH <= 0) return [w, h];
      const sw = desiredW > 0 ? desiredW / w : 0;
      const sh = desiredH > 0 ? desiredH / h : 0;
      const scale = Math.max(sw, sh);
      if (scale <= 0 || scale >= 0.999) return [w, h];
      return [
        Math.max(1, Math.min(w, Math.ceil(w * scale - 1e-6))),
        Math.max(1, Math.min(h, Math.ceil(h * scale - 1e-6))),
      ];
    },

    imageError(request, message) {
      const text = message ? String(message) : 'Image decode failed.';
      FujuDomWeb.deliver(() => {
        if (FujuDomWeb.writeStrings(text)) FujuDomWeb.call(FujuDomWeb.IMAGE, request, 0, text.length, 0, 0, 0, 0, 0);
        else FujuDomWeb.call(FujuDomWeb.IMAGE, request, 0, 0, 0, 0, 0, 0, 0);
      });
    },

    imageCanvasPixels(source, width, height) {
      const canvas = document.createElement('canvas');
      canvas.width = width;
      canvas.height = height;
      const ctx = canvas.getContext('2d', { willReadFrequently: true });
      if (!ctx) throw new Error('Canvas 2D context is unavailable.');
      ctx.drawImage(source, 0, 0, width, height);
      const data = ctx.getImageData(0, 0, width, height).data;
      return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
    },

    async decodeImage(request, bytes, wantPixels, desiredW, desiredH) {
      const mime = FujuDomWeb.sniffImageMime(bytes);
      const canUseImageDecoder = typeof ImageDecoder === 'function'
        && (mime === 'image/gif' || mime === 'image/webp' || mime === 'image/avif')
        && await ImageDecoder.isTypeSupported(mime).catch(() => false);

      if (canUseImageDecoder) {
        let decoder = null;
        try {
          decoder = new ImageDecoder({ data: bytes, type: mime, preferAnimation: true });
          await decoder.tracks.ready;
          const track = decoder.tracks.selectedTrack;
          if (!track) throw new Error('The image has no decodable track.');
          const frameCount = Math.max(1, track.frameCount | 0);
          const animated = track.animated || frameCount > 1;
          const first = await decoder.decode({ frameIndex: 0, completeFramesOnly: true });
          let intrinsicW = 0;
          let intrinsicH = 0;
          try {
            intrinsicW = first.image.displayWidth || first.image.codedWidth || 0;
            intrinsicH = first.image.displayHeight || first.image.codedHeight || 0;
            if (intrinsicW <= 0 || intrinsicH <= 0) throw new Error('The image has no size.');
            if (!wantPixels) {
              FujuDomWeb.deliver(() => FujuDomWeb.call(FujuDomWeb.IMAGE, request, 1, intrinsicW, intrinsicH, animated ? 1 : 0, 0, 0, 0));
              return;
            }
            const [targetW, targetH] = FujuDomWeb.imageCoverSize(intrinsicW, intrinsicH, desiredW, desiredH);
            const rawLoops = track.repetitionCount;
            const loopCount = !animated ? 1 : (!Number.isFinite(rawLoops) ? 0 : Math.max(1, Math.round(rawLoops) + 1));
            FujuDomWeb.deliver(() => FujuDomWeb.call(FujuDomWeb.IMAGE, request, 2, targetW, targetH, intrinsicW, intrinsicH, frameCount, loopCount));

            for (let i = 0; i < frameCount; i++) {
              const res = i === 0 ? first : await decoder.decode({ frameIndex: i, completeFramesOnly: true });
              try {
                const pixels = FujuDomWeb.imageCanvasPixels(res.image, targetW, targetH);
                const durationMs = animated ? Math.max(0, Math.round((res.image.duration || 0) / 1000)) : 0;
                FujuDomWeb.deliver(() => {
                  if (!FujuDomWeb.writeBytes(pixels)) {
                    FujuDomWeb.call(FujuDomWeb.IMAGE, request, 0, 0, 0, 0, 0, 0, 0);
                    return;
                  }
                  FujuDomWeb.call(FujuDomWeb.IMAGE, request, 3, i, durationMs, pixels.length, 0, 0, 0);
                });
              } finally {
                if (i !== 0 && res.image) res.image.close();
              }
            }
            FujuDomWeb.deliver(() => FujuDomWeb.call(FujuDomWeb.IMAGE, request, 4, 0, 0, 0, 0, 0, 0));
          } finally {
            if (first.image) first.image.close();
          }
          return;
        } finally {
          if (decoder) decoder.close();
        }
      }

      const blob = mime ? new Blob([bytes], { type: mime }) : new Blob([bytes]);
      const bitmap = await createImageBitmap(blob, { imageOrientation: 'from-image', premultiplyAlpha: 'none' });
      try {
        const intrinsicW = bitmap.width | 0;
        const intrinsicH = bitmap.height | 0;
        if (intrinsicW <= 0 || intrinsicH <= 0) throw new Error('The image has no size.');
        if (!wantPixels) {
          FujuDomWeb.deliver(() => FujuDomWeb.call(FujuDomWeb.IMAGE, request, 1, intrinsicW, intrinsicH, 0, 0, 0, 0));
          return;
        }
        const [targetW, targetH] = FujuDomWeb.imageCoverSize(intrinsicW, intrinsicH, desiredW, desiredH);
        const pixels = FujuDomWeb.imageCanvasPixels(bitmap, targetW, targetH);
        FujuDomWeb.deliver(() => FujuDomWeb.call(FujuDomWeb.IMAGE, request, 2, targetW, targetH, intrinsicW, intrinsicH, 1, 1));
        FujuDomWeb.deliver(() => {
          if (!FujuDomWeb.writeBytes(pixels)) {
            FujuDomWeb.call(FujuDomWeb.IMAGE, request, 0, 0, 0, 0, 0, 0, 0);
            return;
          }
          FujuDomWeb.call(FujuDomWeb.IMAGE, request, 3, 0, 0, pixels.length, 0, 0, 0);
        });
        FujuDomWeb.deliver(() => FujuDomWeb.call(FujuDomWeb.IMAGE, request, 4, 0, 0, 0, 0, 0, 0));
      } finally {
        bitmap.close();
      }
    },

    textCanvas: null,
    textFont: null,
    textContext(family, language, weight, italic, rtl, size) {
      if (!FujuDomWeb.textCanvas) {
        const canvas = document.createElement('canvas');
        canvas.width = canvas.height = 64;
        canvas.setAttribute('aria-hidden', 'true');
        canvas.style.cssText = 'position:fixed;left:0;top:0;width:1px;height:1px;visibility:hidden;pointer-events:none;';
        document.body.appendChild(canvas);
        FujuDomWeb.textCanvas = canvas.getContext('2d', { willReadFrequently: true });
      }
      const ctx = FujuDomWeb.textCanvas;
      const lang = language || navigator.language || '';
      const font = (italic ? 'italic ' : '') + weight + ' ' + size + 'px ' + (family ? JSON.stringify(family) + ', ' : '') + 'sans-serif';
      const key = font + '|' + lang + '|' + rtl;
      if (FujuDomWeb.textFont !== key) {
        FujuDomWeb.textFont = key;
        if (ctx.canvas.lang !== lang) ctx.canvas.lang = lang;
        if ('lang' in ctx) ctx.lang = lang;
        ctx.font = font;
        // Text spans set font-kerning: normal; the canvas's default (auto) leaves kerning to the browser, and Firefox
        // then measures Japanese in its fallback font without the kerning it draws the span with.
        ctx.fontKerning = 'normal';
        // And they advance by unhinted widths, which the canvas measures with where it can.
        if ('textRendering' in ctx) ctx.textRendering = 'geometricPrecision';
        ctx.direction = rtl ? 'rtl' : 'ltr';
        ctx.textAlign = 'left';
        ctx.textBaseline = 'alphabetic';
        ctx.fillStyle = '#000';
      }
      return ctx;
    },

    hostElement() {
      if (FujuDomWeb.host) return FujuDomWeb.host;
      FujuDomWeb.host = document.getElementById('fuju') || document.querySelector('[data-fuju]') || document.body;
      return FujuDomWeb.host;
    },

    isFullScreen() {
      return (document.fullscreenElement || document.webkitFullscreenElement || null) === FujuDomWeb.hostElement();
    },

    layer() {
      return FujuDomWeb.isFullScreen() ? FujuDomWeb.hostElement() : document.body;
    },

    reportState(w, state = w && w.main && FujuDomWeb.isFullScreen() ? 3 : 0) {
      if (!w || w.closed) return;
      FujuDomWeb.deliver(() => FujuDomWeb.call(FujuDomWeb.STATE, w.id, state));
    },

    // Only the main window has a full screen, the browser's own; the browser allows it for a while after the user's click
    // or key. A state the page does not take is answered with the state it is in.
    setState(id, state) {
      const w = FujuDomWeb.windows.get(id);
      if (!w || w.closed) return;
      w.wantsFullScreen = w.main && state === 3;
      if (w.enteringFullScreen) return; // Answered once the browser has entered, and left again if not wanted then.
      const host = FujuDomWeb.hostElement();
      const full = FujuDomWeb.isFullScreen();
      const refused = () => {
        w.enteringFullScreen = false;
        FujuDomWeb.reportState(w);
      };
      try {
        if (w.wantsFullScreen && !full && (host.requestFullscreen || host.webkitRequestFullscreen)) {
          const entered = (host.requestFullscreen || host.webkitRequestFullscreen).call(host);
          if (!entered || !entered.then) return;
          w.enteringFullScreen = true;
          entered.then(() => {
            w.enteringFullScreen = false;
            if (!w.wantsFullScreen) {
              FujuDomWeb.setState(id, 0);
              return;
            }
            // A person who leaves at once can be out before the first fullscreenchange, whose events then only say that
            // the page is not in full screen, as a refusal does: the entry is reported from here.
            FujuDomWeb.reportState(w, 3);
            if (w.wantsFullScreen && !FujuDomWeb.isFullScreen()) FujuDomWeb.reportState(w);
          }, refused);
        } else if (!w.wantsFullScreen && full && (document.exitFullscreen || document.webkitExitFullscreen)) {
          const left = (document.exitFullscreen || document.webkitExitFullscreen).call(document);
          if (left && left.catch) left.catch(refused);
        } else {
          FujuDomWeb.reportState(w);
        }
      } catch {
        refused();
      }
    },

    onFullScreenChange() {
      const layer = FujuDomWeb.layer();
      for (const w of FujuDomWeb.windows.values()) {
        if (!w.main && w.element.parentNode !== layer) layer.appendChild(w.element);
      }
      for (const w of FujuDomWeb.windows.values()) {
        if (w.main) FujuDomWeb.reportState(w);
      }
    },

    modifiers(e) {
      let m = 0;
      if (e.shiftKey) m |= 1;
      if (e.ctrlKey) m |= 2;
      if (e.altKey) m |= 4;
      if (e.metaKey) m |= 8;
      if (e.getModifierState) {
        if (e.getModifierState('CapsLock')) m |= 256;
        if (e.getModifierState('NumLock')) m |= 512;
      }
      return m;
    },

    isApple() {
      const platform = (navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || '';
      return /mac|iphone|ipad|ipod/i.test(platform);
    },

    isNativeFieldTarget(el) {
      return !!(el && el.hasAttribute && el.hasAttribute('data-fuju-field'));
    },

    windowOwnsFocus(w) {
      const active = document.activeElement;
      if (!active) return false;
      if (active === w.input || active === w.password) return true;
      if (w.a11yRoot && w.a11yRoot.contains(active)) return true;
      if (FujuDomWeb.isNativeFieldTarget(active)) {
        if (active.__fujuRootWindowId === w.id) return true;
        return !!(w.element && w.element.contains(active));
      }
      return false;
    },

    CURSORS: ['default', 'pointer', 'text', 'vertical-text', 'crosshair', 'grab', 'grabbing', 'not-allowed', 'copy',
      'alias', 'context-menu', 'help', 'wait', 'progress', 'move', 'ew-resize', 'ns-resize', 'nwse-resize', 'nesw-resize',
      'col-resize', 'row-resize', 'zoom-in', 'zoom-out', 'none'],

    // The CSS of each Fuju blend mode the sink sends, by its number.
    BLEND_MODES: ['normal', 'multiply', 'screen', 'overlay', 'darken', 'lighten', 'color-dodge', 'color-burn', 'hard-light',
      'soft-light', 'difference', 'exclusion', 'hue', 'saturation', 'color', 'luminosity', 'plus-lighter'],

    LINE_JOINS: ['miter', 'round', 'bevel'],
    LINE_CAPS: ['butt', 'round', 'square'],

    INPUT_MODES: ['text', 'text', 'text', 'decimal', 'tel', 'email', 'url', 'search'],

    createSurface(w) {
      const surface = document.createElement('div');
      surface.className = 'fuju-surface';
      // Important: never set aria-hidden on the surface root itself so focusable native fields inside it remain valid.
      surface.style.cssText = 'position:absolute;inset:0;overflow:hidden;overflow:clip;isolation:isolate;' +
        'touch-action:none;user-select:none;-webkit-user-select:none;outline:none;cursor:' + FujuDomWeb.CURSORS[w.cursor];
      w.element.insertBefore(surface, w.element.firstChild);
      w.surface = surface;
      w.nodes = new Map();
      w.nodes.set(0, surface);
      w.bitmaps = new Map();
      FujuDomWeb.attachSurface(w);
      return surface;
    },

    measure(w, entry) {
      const rect = w.surface.getBoundingClientRect();
      let cssWidth = rect.width, cssHeight = rect.height;
      if (entry && entry.contentBoxSize && entry.contentBoxSize[0]) {
        cssWidth = entry.contentBoxSize[0].inlineSize;
        cssHeight = entry.contentBoxSize[0].blockSize;
      }
      const dpr = window.devicePixelRatio || 1;
      const pxWidth = Math.max(0, Math.round(cssWidth * dpr));
      const pxHeight = Math.max(0, Math.round(cssHeight * dpr));
      return { cssWidth, cssHeight, pxWidth, pxHeight, dpr };
    },

    onResize(w, entry) {
      if (w.closed) return;
      const m = FujuDomWeb.measure(w, entry);
      const old = w.metrics;
      if (old && old.cssWidth === m.cssWidth && old.cssHeight === m.cssHeight && old.pxWidth === m.pxWidth &&
          old.pxHeight === m.pxHeight && old.dpr === m.dpr) return;
      w.metrics = m;
      FujuDomWeb.deliver(() => FujuDomWeb.call(FujuDomWeb.RESIZE, w.id, m.cssWidth, m.cssHeight, m.pxWidth, m.pxHeight, m.dpr));
      if (w.frameRequested && !w.closed) {
        cancelAnimationFrame(w.frameHandle);
        FujuDomWeb.runFrame(w, performance.now());
      }
    },

    watchScale(w) {
      if (w.scaleQuery) w.scaleQuery.removeEventListener('change', w.onScale);
      w.scaleQuery = matchMedia('(resolution: ' + (window.devicePixelRatio || 1) + 'dppx)');
      w.onScale = () => { FujuDomWeb.onResize(w, null); FujuDomWeb.watchScale(w); };
      w.scaleQuery.addEventListener('change', w.onScale);
    },

    runFrame(w, time) {
      w.frameRequested = false;
      w.frameHandle = 0;
      if (w.closed) return;
      FujuDomWeb.deliver(() => FujuDomWeb.call(FujuDomWeb.FRAME, w.id, time));
      if (!FujuDomWeb.firstFrameReported) {
        FujuDomWeb.firstFrameReported = true;
        const host = FujuDomWeb.hostElement();
        host.removeAttribute('data-fuju-loading');
        host.dispatchEvent(new CustomEvent('fuju:first-frame', { bubbles: true, detail: { time: performance.now() } }));
      }
    },

    position(w, e) {
      const rect = w.surface.getBoundingClientRect();
      return [e.clientX - rect.left, e.clientY - rect.top];
    },

    pointer(w, e, kind, button, clicks) {
      const [x, y] = FujuDomWeb.position(w, e);
      const type = e.pointerType === 'touch' ? 1 : e.pointerType === 'pen' ? 2 : 0;
      const id = type === 0 ? 0 : e.pointerId >>> 0;
      FujuDomWeb.deliver(() => FujuDomWeb.call(FujuDomWeb.POINTER, w.id, kind, id, type, button, clicks, x, y, FujuDomWeb.modifiers(e)));
    },

    touchAt: -10000,
    followsTouch() {
      return performance.now() - FujuDomWeb.touchAt < 1000;
    },

    MOVE: 0, DOWN: 1, UP: 2, LEAVE: 3, CANCEL: 4,
    button(b) { return b === 0 ? 1 : b === 2 ? 2 : b === 1 ? 3 : -1; },

    attachSurface(w) {
      const surface = w.surface;
      const touches = new Set();
      const on = (type, fn, options) => surface.addEventListener(type, fn, options);

      on('mousedown', (e) => {
        const nativeField = FujuDomWeb.isNativeFieldTarget(e.target);
        if (!nativeField) e.preventDefault();
        if (FujuDomWeb.followsTouch()) return;
        const b = FujuDomWeb.button(e.button);
        if (b > 0) FujuDomWeb.pointer(w, e, FujuDomWeb.DOWN, b, e.detail);
        if (!w.isPopup && !nativeField && !FujuDomWeb.isNativeFieldTarget(document.activeElement)) FujuDomWeb.focusInput(w);
      });
      on('mouseup', (e) => {
        if (FujuDomWeb.followsTouch()) return;
        const b = FujuDomWeb.button(e.button);
        if (b > 0) FujuDomWeb.pointer(w, e, FujuDomWeb.UP, b, e.detail);
        if (!w.isPopup && w.textInput && w.textInput.active && !FujuDomWeb.isNativeFieldTarget(document.activeElement)) {
          FujuDomWeb.focusInput(w);
        }
      });
      on('pointerdown', (e) => {
        if (e.pointerType === 'touch') touches.add(e.pointerId);
        const nativeField = FujuDomWeb.isNativeFieldTarget(e.target);
        if (!nativeField) {
          try { surface.setPointerCapture(e.pointerId); } catch (_) { }
        }
        if (e.pointerType === 'mouse') return;
        if (!nativeField) e.preventDefault();
        FujuDomWeb.touchAt = performance.now();
        const b = FujuDomWeb.button(e.button);
        if (b > 0) FujuDomWeb.pointer(w, e, FujuDomWeb.DOWN, b, 0);
        if (!w.isPopup && !nativeField && !FujuDomWeb.isNativeFieldTarget(document.activeElement)) FujuDomWeb.focusInput(w);
      });
      on('pointerup', (e) => {
        touches.delete(e.pointerId);
        if (e.pointerType === 'mouse') return;
        FujuDomWeb.touchAt = performance.now();
        const b = FujuDomWeb.button(e.button);
        if (b > 0) FujuDomWeb.pointer(w, e, FujuDomWeb.UP, b, 0);
        if (w.isPopup || !w.textInput || !w.textInput.active || FujuDomWeb.isNativeFieldTarget(document.activeElement)) return;
        const focused = document.activeElement;
        if ((focused === w.input || focused === w.password) && w.focusedReadOnly) focused.blur();
        FujuDomWeb.focusInput(w);
      });
      on('pointermove', (e) => {
        if (e.button >= 0 && e.pointerType !== 'mouse') {
          const b = FujuDomWeb.button(e.button);
          if (b > 0) FujuDomWeb.pointer(w, e, (e.buttons & (1 << e.button)) ? FujuDomWeb.DOWN : FujuDomWeb.UP, b, 0);
          return;
        }
        FujuDomWeb.pointer(w, e, FujuDomWeb.MOVE, 0, 0);
      });
      on('pointercancel', (e) => {
        touches.delete(e.pointerId);
        FujuDomWeb.pointer(w, e, FujuDomWeb.CANCEL, 0, 0);
      });
      // Safari also emits gesture events for fingers, which the core already follows through pointer events.
      let gesturing = false;
      const gesture = (e, phase) => {
        e.preventDefault();
        if (phase === 0) gesturing = !touches.size;
        if (!gesturing) return;
        if (phase === 2) gesturing = false;
        const [x, y] = FujuDomWeb.position(w, e);
        const scale = Number.isFinite(e.scale) && e.scale > 0 ? e.scale : 1;
        const degrees = Number.isFinite(e.rotation) ? e.rotation : 0;
        FujuDomWeb.deliver(() => FujuDomWeb.call(FujuDomWeb.PINCH, w.id, phase, x, y, scale, degrees));
      };
      on('gesturestart', (e) => gesture(e, 0), { passive: false });
      on('gesturechange', (e) => gesture(e, 1), { passive: false });
      on('gestureend', (e) => gesture(e, 2), { passive: false });
      on('pointerleave', (e) => FujuDomWeb.pointer(w, e, FujuDomWeb.LEAVE, 0, 0));
      on('contextmenu', (e) => {
        if (!FujuDomWeb.isNativeFieldTarget(e.target)) e.preventDefault();
      });
      on('wheel', (e) => {
        // A multiline field that can still scroll that way scrolls itself; the rest goes to Fuju.
        if (FujuDomWeb.fieldScrolls(e.target, e.deltaX, e.deltaY)) return;
        e.preventDefault();
        const [x, y] = FujuDomWeb.position(w, e);
        const legacy = e.wheelDeltaY !== undefined ? e.wheelDeltaY : 0;
        const legacyX = e.wheelDeltaX !== undefined ? e.wheelDeltaX : 0;
        const notched = e.deltaMode !== 0 || ((legacy !== 0 || legacyX !== 0) && legacy % 120 === 0 && legacyX % 120 === 0) ? 1 : 0;
        FujuDomWeb.deliver(() => FujuDomWeb.call(FujuDomWeb.WHEEL, w.id, x, y, e.deltaX, e.deltaY, e.deltaMode, notched, FujuDomWeb.modifiers(e)));
      }, { passive: false });

      w.observer = new ResizeObserver((entries) => {
        for (const entry of entries) FujuDomWeb.onResize(w, entry);
      });
      try {
        w.observer.observe(surface, { box: 'device-pixel-content-box' });
      } catch (_) {
        w.observer.observe(surface);
      }
    },

    // The hidden inputs are hidden from assistive technology except while one has the focus, when hiding it would hide
    // the focus (browsers warn of that): only while Fuju's focused element takes text without a native field, or while
    // the window has no accessibility mirror. Then it is named after what has the focus in the mirror, or after the
    // window, so that it is never an unnamed text box.
    exposeHiddenInput(w, input) {
      const focused = w.a11yFocused && w.a11yFocused.isConnected ? w.a11yFocused : null;
      const name = (focused && (focused.getAttribute('aria-label') || focused.textContent || '').trim()) ||
        w.element.getAttribute('aria-label') || document.title || 'Application';
      if (input.getAttribute('aria-label') !== name) input.setAttribute('aria-label', name);
      input.removeAttribute('aria-hidden');
    },

    hideInactiveInput(input) {
      if (document.activeElement !== input && !input.hasAttribute('aria-hidden')) {
        input.setAttribute('aria-hidden', 'true');
        input.removeAttribute('aria-label');
      }
    },

    fieldScrolls(target, dx, dy) {
      if (!FujuDomWeb.isNativeFieldTarget(target) || target.tagName !== 'TEXTAREA') return false;
      const canY = dy < 0 ? target.scrollTop > 0 : dy > 0 && target.scrollTop + target.clientHeight < target.scrollHeight - 1;
      const canX = dx < 0 ? target.scrollLeft > 0 : dx > 0 && target.scrollLeft + target.clientWidth < target.scrollWidth - 1;
      return canY || canX;
    },

    focusHiddenInput(w, input) {
      FujuDomWeb.exposeHiddenInput(w, input);
      if (document.activeElement !== input) input.focus({ preventScroll: true });
    },

    // The element that has the page's focus while the window has it, where keys arrive and what assistive technology
    // sees as focused: while text input is active without a native field, the hidden input of its kind; otherwise the
    // mirror of Fuju's focused element, or the window's, or (without a mirror) the hidden input. A native field that has
    // Fuju's focus takes the page's itself (fuju_domweb_textfield_set_focused); it is never the target here, so that
    // a field Fuju takes the focus from (`leaving`) hands it to the window.
    focusTarget(w, leaving) {
      if (w.textInput.active) return w.textInput.purpose === 2 ? w.password : w.input;
      const focused = w.a11yFocused && w.a11yFocused.isConnected ? w.a11yFocused : null;
      if (focused) return focused;
      if (w.a11yFocusedField && w.a11yFocusedField !== leaving && !w.a11yFocusedField.disposed) return null;
      return (w.a11yWindow && w.a11yWindow.isConnected ? w.a11yWindow : null) || w.input;
    },

    // The window's own element: its place in the mirror, or the hidden input before there is one.
    focusWindowElement(w) {
      const target = w.a11yWindow && w.a11yWindow.isConnected ? w.a11yWindow : null;
      if (!target) {
        FujuDomWeb.focusHiddenInput(w, w.input);
        return;
      }
      FujuDomWeb.a11yFocusing = true;
      try {
        target.focus({ preventScroll: true });
      } finally {
        FujuDomWeb.a11yFocusing = false;
      }
    },

    focusInput(w, leaving) {
      const target = FujuDomWeb.focusTarget(w, leaving);
      if (!target) return;
      if (target === w.input || target === w.password) {
        FujuDomWeb.focusHiddenInput(w, target);
        return;
      }
      if (document.activeElement === target) return;
      FujuDomWeb.a11yFocusing = true;
      try {
        target.focus({ preventScroll: true });
      } finally {
        FujuDomWeb.a11yFocusing = false;
      }
    },

    createInput(w, tag) {
      const input = document.createElement(tag);
      if (tag === 'input') input.type = 'password';
      input.setAttribute('autocomplete', 'off');
      input.setAttribute('autocorrect', 'off');
      input.setAttribute('autocapitalize', 'off');
      input.setAttribute('spellcheck', 'false');
      input.setAttribute('aria-hidden', 'true');
      input.tabIndex = -1;
      input.readOnly = true;
      input.setAttribute('inputmode', 'none');
      input.style.cssText = 'position:absolute;left:0;top:0;width:1px;height:1px;padding:0;margin:0;border:0;' +
        'outline:none;resize:none;overflow:hidden;opacity:0;color:transparent;background:transparent;' +
        'caret-color:transparent;font-size:16px;line-height:1;white-space:pre;z-index:-1;';
      w.element.appendChild(input);
      FujuDomWeb.attachInput(w, input);
      return input;
    },

    sendText(w, kind, text, start, length) {
      FujuDomWeb.deliver(() => {
        if (FujuDomWeb.writeStrings(text)) FujuDomWeb.call(FujuDomWeb.TEXT, w.id, kind, text.length, start, length);
      });
    },

    reportComposition(w, input) {
      if (!w.composing) return;
      const text = input.value;
      const start = input.selectionStart || 0;
      const length = Math.max(0, (input.selectionEnd || 0) - start);
      if (text === w.lastComposition && start === w.lastSelection && length === w.lastSelectionLength) return;
      w.lastComposition = text;
      w.lastSelection = start;
      w.lastSelectionLength = length;
      FujuDomWeb.sendText(w, 2, text, start, length);
    },

    attachInput(w, input) {
      const on = (type, fn) => input.addEventListener(type, fn);
      on('keydown', (e) => {
        if (e.isComposing || e.keyCode === 229) return;
        if (e.code === 'Backspace' || e.code === 'Delete') w.lastDeleteKeyAt = performance.now();
        FujuDomWeb.key(w, e, 0);
      });
      on('keyup', (e) => {
        if (e.isComposing) return;
        FujuDomWeb.key(w, e, 1);
      });
      on('beforeinput', (e) => {
        if (!w.textInput.active) { e.preventDefault(); return; }
        const type = e.inputType || '';
        if (!e.isComposing && !w.composing && (type === 'deleteContentBackward' || type === 'deleteContentForward')) {
          if (performance.now() - (w.lastDeleteKeyAt || 0) > 50) {
            e.preventDefault();
            const k = type === 'deleteContentForward' ? 'Delete' : 'Backspace';
            const synth = { code: k, key: k, shiftKey: false, ctrlKey: false, altKey: false, metaKey: false, repeat: false };
            FujuDomWeb.key(w, synth, 0);
            FujuDomWeb.key(w, synth, 1);
          }
        }
      });
      on('input', (e) => {
        if (!w.textInput.active) { input.value = ''; return; }
        if (e.isComposing || w.composing) { FujuDomWeb.reportComposition(w, input); return; }
        const type = e.inputType || '';
        if (type === 'insertCompositionText' || type === 'insertFromComposition' || w.compositionJustEnded) return;
        if (type === 'insertText' || type === 'insertReplacementText') {
          const data = e.data !== null && e.data !== undefined ? e.data : input.value;
          if (data) FujuDomWeb.sendText(w, 0, data, 0, 0);
        } else if ((type === 'insertLineBreak' || type === 'insertParagraph') && w.textInput.purpose === 1) {
          FujuDomWeb.sendText(w, 0, '\n', 0, 0);
        }
        input.value = '';
      });
      on('compositionstart', () => {
        if (!w.textInput.active || w.discardComposition) return;
        w.composing = true;
        w.lastComposition = null;
        input.value = '';
        FujuDomWeb.sendText(w, 1, '', 0, 0);
      });
      on('compositionupdate', () => setTimeout(() => FujuDomWeb.reportComposition(w, input), 0));
      on('compositionend', (e) => {
        if (!w.composing) return;
        w.composing = false;
        if (w.discardComposition) return;
        const data = e.data || '';
        if (data) FujuDomWeb.sendText(w, 0, data, 0, 0);
        FujuDomWeb.sendText(w, 3, '', 0, 0);
        w.compositionJustEnded = true;
        setTimeout(() => { w.compositionJustEnded = false; if (!w.composing) input.value = ''; }, 0);
      });
      on('focus', () => {
        FujuDomWeb.exposeHiddenInput(w, input);
        w.focusedReadOnly = input.readOnly;
        FujuDomWeb.setFocus(w, document.hasFocus());
      });
      on('blur', () => queueMicrotask(() => {
        FujuDomWeb.hideInactiveInput(input);
        if (!FujuDomWeb.windowOwnsFocus(w)) FujuDomWeb.setFocus(w, false);
      }));
      on('paste', (e) => FujuDomWeb.onPaste(w, e));
    },

    setFocus(w, focused) {
      if (w.closed || w.focused === focused) return;
      w.focused = focused;
      // A window that loses the focus with the page is given it back when the page has it again (the window's focus
      // event), even when the browser has no element to give it to.
      w.deactivated = !focused && !document.hasFocus();
      // Counts the focus changes reported to Fuju; the verification scripts read it.
      w.element.__fujuFocusReports = (w.element.__fujuFocusReports || 0) + 1;
      if (!focused && w.composing) w.composing = false;
      FujuDomWeb.deliver(() => FujuDomWeb.call(FujuDomWeb.FOCUS, w.id, focused ? 1 : 0));
    },

    key(w, e, up) {
      FujuDomWeb.keyDispatching = true;
      FujuDomWeb.keyKeepsDefault = false;
      let handled = 0;
      try {
        handled = FujuDomWeb.deliver(() => FujuDomWeb.writeStrings(e.code || '', e.key || '')
          ? FujuDomWeb.call(FujuDomWeb.KEY, w.id, up, (e.code || '').length, (e.key || '').length, FujuDomWeb.modifiers(e), e.repeat ? 1 : 0)
          : 0) || 0;
      } finally {
        FujuDomWeb.keyDispatching = false;
      }
      if (handled && !FujuDomWeb.keyKeepsDefault && typeof e.preventDefault === 'function') e.preventDefault();
      const pending = FujuDomWeb.pendingReads;
      if (pending) {
        setTimeout(() => {
          if (FujuDomWeb.pendingReads !== pending) return;
          FujuDomWeb.pendingReads = null;
          for (const [request, kind] of pending) {
            if (kind === FujuDomWeb.PASTED_FILES) FujuDomWeb.readPastedFiles(request);
            else if (kind === FujuDomWeb.PASTED_IMAGE) FujuDomWeb.fileResult(request, 1);
            else FujuDomWeb.clipboardResult(request, 0, '');
          }
        }, 0);
      }
      return !!handled;
    },

    // The kinds of a pending read that asks for a paste's files or its image; the others are ClipboardRead's.
    PASTED_FILES: -1,
    PASTED_IMAGE: -2,

    // ClipboardRead in BrowserClipboard.cs: plain, HTML, has plain, has HTML. getData is available only
    // during the event. What it carried answers every read until the next key, click or write, or for five seconds: an
    // application may ask for HTML or files first and then for the plain text.
    rememberPaste(e) {
      const data = e.clipboardData;
      const read = (type) => data && data.types.includes(type) ? data.getData(type) : null;
      const paste = { plain: read('text/plain'), html: read('text/html') };
      FujuDomWeb.pasted = paste;
      FujuDomWeb.pastedFiles = data ? Array.from(data.files) : [];
      clearTimeout(FujuDomWeb.pasteTimeout);
      FujuDomWeb.pasteTimeout = setTimeout(FujuDomWeb.forgetPaste, 5000);
    },

    forgetPaste() {
      FujuDomWeb.pasted = null;
      FujuDomWeb.pastedFiles = null;
    },

    // Answers a file request with the files of the paste just made; status 1 when it carried none.
    readPastedFiles(request) {
      const files = FujuDomWeb.pastedFiles;
      FujuDomWeb.fileTask(request, () => {
        if (files && files.length) FujuDomWeb.fileItems(request, files);
        else FujuDomWeb.fileResult(request, 1);
      });
    },

    // Answers a file request with the image of the paste just made, or the clipboard's at another time, as a PNG file;
    // status 1 when there is none or the browser refuses it.
    readImage(request) {
      const files = FujuDomWeb.pastedFiles;
      FujuDomWeb.fileTask(request, async () => {
        let png = null;
        try {
          let image = files && files.find((file) => file.type.startsWith('image/'));
          if (!files && navigator.clipboard && navigator.clipboard.read) {
            for (const item of await navigator.clipboard.read()) {
              const type = item.types.includes('image/png') ? 'image/png' : item.types.find((t) => t.startsWith('image/'));
              if (!type) continue;
              image = await item.getType(type);
              break;
            }
          }
          if (image) png = image.type === 'image/png' ? image : await FujuDomWeb.encodePng(image);
        } catch (_) { /* refused, or not an image the browser reads */ }
        if (png) FujuDomWeb.fileItems(request, [new File([png], 'image.png', { type: 'image/png' })]);
        else FujuDomWeb.fileResult(request, 1);
      });
    },

    async encodePng(image) {
      const bitmap = await createImageBitmap(image);
      const canvas = document.createElement('canvas');
      canvas.width = bitmap.width;
      canvas.height = bitmap.height;
      canvas.getContext('2d').drawImage(bitmap, 0, 0);
      bitmap.close();
      return new Promise((resolve) => canvas.toBlob(resolve, 'image/png'));
    },

    // Puts a PNG file on the clipboard; whether the browser did.
    async writeImage(bytes) {
      FujuDomWeb.forgetPaste();
      try {
        await navigator.clipboard.write([new ClipboardItem({ 'image/png': new Blob([bytes], { type: 'image/png' }) })]);
        return true;
      } catch (_) {
        return false; // refused, or a page without the asynchronous clipboard (plain HTTP)
      }
    },

    onPaste(w, e) {
      e.preventDefault();
      const pending = FujuDomWeb.pendingReads;
      if (pending) {
        FujuDomWeb.pendingReads = null;
        FujuDomWeb.rememberPaste(e);
        const paste = FujuDomWeb.pasted;
        for (const [request, kind] of pending) {
          if (kind === FujuDomWeb.PASTED_FILES) FujuDomWeb.readPastedFiles(request);
          else if (kind === FujuDomWeb.PASTED_IMAGE) FujuDomWeb.readImage(request);
          else FujuDomWeb.readClipboard(kind, paste).then((text) => FujuDomWeb.clipboardResult(request, text === null ? 0 : 1, text || ''));
        }
      } else if (w && w.textInput.active && e.clipboardData) {
        // A paste from the browser's own menu: the application's paste command, whose reads the event answers.
        FujuDomWeb.rememberPaste(e);
        FujuDomWeb.sendText(w, 4, '', 0, 0);
      }
    },

    async readClipboard(kind, pasted = FujuDomWeb.pasted) {
      const html = (kind & 1) !== 0, check = kind >= 2;
      if (pasted) {
        const data = html ? pasted.html : pasted.plain;
        return check && data !== null ? '1' : data;
      }
      const clipboard = navigator.clipboard;
      if (!clipboard) return null;
      if (!html && !check && clipboard.readText) return clipboard.readText();
      if (!clipboard.read) return null;
      const type = html ? 'text/html' : 'text/plain';
      for (const item of await clipboard.read()) {
        if (!item.types.includes(type)) continue;
        if (check) return '1';
        return (await item.getType(type)).text();
      }
      return null;
    },

    clipboardResult(request, status, text) {
      FujuDomWeb.deliver(() => {
        const ok = status === 1 && FujuDomWeb.writeStrings(text);
        FujuDomWeb.call(FujuDomWeb.CLIPBOARD, request, ok ? 1 : status === 1 ? 0 : status, ok ? text.length : 0);
      });
    },

    copyCommand(value, html) {
      FujuDomWeb.pendingCopy = value;
      FujuDomWeb.pendingCopyHtml = html;
      let ok = false;
      try {
        ok = document.execCommand('copy');
      } catch (_) {
        ok = false;
      } finally {
        FujuDomWeb.pendingCopy = null;
        FujuDomWeb.pendingCopyHtml = null;
      }
      return ok ? 1 : -1;
    },

    measureInsets() {
      if (!FujuDomWeb.safeAreaProbe) {
        const p = document.createElement('div');
        p.setAttribute('aria-hidden', 'true');
        p.style.cssText = 'position:fixed;left:0;top:0;width:0;height:0;visibility:hidden;pointer-events:none;' +
          'padding:env(safe-area-inset-top,0px) env(safe-area-inset-right,0px) env(safe-area-inset-bottom,0px) env(safe-area-inset-left,0px);';
        FujuDomWeb.safeAreaProbe = p;
      }
      const probe = FujuDomWeb.safeAreaProbe;
      if (!probe.isConnected && document.body) document.body.appendChild(probe);
      let st = 0, sr = 0, sb = 0, sl = 0;
      if (probe.isConnected) {
        const cs = getComputedStyle(probe);
        st = parseFloat(cs.paddingTop) || 0;
        sr = parseFloat(cs.paddingRight) || 0;
        sb = parseFloat(cs.paddingBottom) || 0;
        sl = parseFloat(cs.paddingLeft) || 0;
      }
      let kb = 0;
      const vv = window.visualViewport;
      if (vv) kb = Math.max(0, Math.round(window.innerHeight - (vv.height + vv.offsetTop)));
      return { st, sr, sb, sl, kt: 0, kr: 0, kb, kl: 0 };
    },

    pushInsetsForWindow(w) {
      if (!w || w.closed || w.isPopup) return;
      const ins = FujuDomWeb.measureInsets();
      const prev = w.lastInsets;
      if (prev && prev.st === ins.st && prev.sr === ins.sr && prev.sb === ins.sb && prev.sl === ins.sl && prev.kb === ins.kb) return;
      w.lastInsets = ins;
      FujuDomWeb.deliver(() => FujuDomWeb.call(FujuDomWeb.SAFE_AREA, w.id, ins.st, ins.sr, ins.sb, ins.sl, ins.kt, ins.kr, ins.kb, ins.kl));
    },

    pushAllInsets() {
      for (const w of FujuDomWeb.windows.values()) {
        if (!w.isPopup) FujuDomWeb.pushInsetsForWindow(w);
      }
    },

    handleGlobalPointerDown(e) {
      if (FujuDomWeb.popups.size === 0) return;
      const target = e.target;
      const list = Array.from(FujuDomWeb.popups.values());
      for (const p of list) {
        if (p.element && target && p.element.contains(target)) return;
      }
      for (let i = list.length - 1; i >= 0; i--) {
        const p = list[i];
        let rootId = p.ownerId;
        while (FujuDomWeb.popups.has(rootId)) rootId = FujuDomWeb.popups.get(rootId).ownerId;
        const owner = FujuDomWeb.windows.get(rootId);
        if (owner && owner.element && target && owner.element.contains(target)) continue;
        FujuDomWeb.deliver(() => FujuDomWeb.call(FujuDomWeb.CLOSE_REQUESTED, p.id));
      }
    },

    // ---- The accessibility mirror ----
    //
    // C# (WebAccessibility.cs) sends the whole tree on each change as JSON: per element its id (lo, hi), tag, input type,
    // attributes (role and ARIA, all decided in C#), text, value, checked, bounds relative to its parent's and what it
    // does. The mirror keeps one DOM element per id across updates and changes only what differs, so the focused
    // element, a screen reader's place in the page and live regions survive; the page's focus follows Fuju's. A native
    // text field has no mirror element: it is the element, and takes the attributes (fieldAttrs); in its place the mirror
    // keeps an empty element that owns it (aria-owns), so that it is read where it is in the tree.

    a11yFocusing: false,

    // The keys a mirror element would act on by itself (a button's click, a check box's toggle, a slider's step, the
    // page's scrolling) do nothing there even when Fuju leaves them: Fuju has had them.
    MIRROR_KEYS: ['Enter', ' ', 'Spacebar', 'ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'Home', 'End', 'PageUp', 'PageDown'],

    a11yKey(id, node) {
      return String(node.hi >>> 0) + ':' + String(node.lo >>> 0);
    },

    // The mirror's root takes the keys, the focus and the clipboard of every mirror element, as the hidden inputs do
    // theirs: a key is Fuju's, and a key Fuju leaves keeps no default action that would act on the mirror.
    createA11yRoot(w) {
      const root = document.createElement('div');
      root.className = 'fuju-a11y';
      root.style.cssText = 'position:absolute;inset:0;overflow:hidden;overflow:clip;pointer-events:none;opacity:0;z-index:-2;';
      const on = (type, fn) => root.addEventListener(type, fn);
      const keepDefault = (e) => {
        if (!e.defaultPrevented && FujuDomWeb.MIRROR_KEYS.includes(e.key)) e.preventDefault();
      };
      on('keydown', (e) => {
        if (e.isComposing || e.keyCode === 229) return;
        FujuDomWeb.key(w, e, 0);
        keepDefault(e);
      });
      on('keyup', (e) => {
        if (e.isComposing) return;
        FujuDomWeb.key(w, e, 1);
        keepDefault(e);
      });
      on('focusin', (e) => {
        const target = e.target;
        // A focus assistive technology moved to an element (not the one Fuju focused) is asked of Fuju.
        if (!FujuDomWeb.a11yFocusing && target.__fujuFocus && target !== w.a11yFocused) {
          FujuDomWeb.deliver(() => FujuDomWeb.call(FujuDomWeb.ACCESSIBILITY, w.id, target.__fujuLo, target.__fujuHi, 1, 0));
        }
        FujuDomWeb.setFocus(w, document.hasFocus());
      });
      on('focusout', () => queueMicrotask(() => {
        if (!w.closed && !FujuDomWeb.windowOwnsFocus(w)) FujuDomWeb.setFocus(w, false);
      }));
      on('paste', (e) => FujuDomWeb.onPaste(null, e));
      w.element.appendChild(root);
      return root;
    },

    a11yCreate(w, node) {
      const tag = node.tag || 'div';
      const el = document.createElement(tag);
      if (tag === 'input') el.type = node.type || 'text';
      if (tag === 'button') el.type = 'button'; // never a form's submit button
      el.__fujuTag = tag;
      el.__fujuType = node.type || '';
      el.__fujuField = node.field === undefined ? -1 : node.field;
      el.__fujuLo = node.lo | 0;
      el.__fujuHi = node.hi | 0;
      el.__fujuAttrs = {};
      el.__fujuValue = '';
      el.setAttribute(node.field === undefined ? 'data-fuju-a11y-id' : 'data-fuju-a11y-slot', FujuDomWeb.a11yKey(w, node));
      el.style.cssText = 'position:absolute;box-sizing:border-box;margin:0;padding:0;border:0;pointer-events:auto;';
      const act = (kind, length) => FujuDomWeb.deliver(() => FujuDomWeb.call(FujuDomWeb.ACCESSIBILITY, w.id, el.__fujuLo, el.__fujuHi, kind, length));
      el.addEventListener('click', (e) => {
        e.stopPropagation();
        // A native check box or radio button changes only when Fuju says so.
        if (tag === 'input' && (el.type === 'checkbox' || el.type === 'radio')) e.preventDefault();
        if (el.__fujuClick) act(0, 0);
      });
      if (tag === 'input' && el.type === 'range') {
        el.addEventListener('input', () => {
          const val = el.value || '';
          if (el.__fujuSetValue) {
            FujuDomWeb.deliver(() => {
              if (FujuDomWeb.writeStrings(val)) FujuDomWeb.call(FujuDomWeb.ACCESSIBILITY, w.id, el.__fujuLo, el.__fujuHi, 2, val.length);
            });
          }
          el.value = el.__fujuValue; // until Fuju's value comes back
        });
      }
      return el;
    },

    // Sets the attributes a list names and removes those the previous one named that this one does not.
    applyAttrs(el, old, attrs) {
      for (const name in old) {
        if (!(name in attrs)) el.removeAttribute(name);
      }
      for (const name in attrs) {
        if (old[name] !== attrs[name] || el.getAttribute(name) !== attrs[name]) el.setAttribute(name, attrs[name]);
      }
    },

    // A native field's attributes from the mirror (or none, when no element of the tree is the field), and whether it
    // is the focused element.
    applyFieldA11y(f, attrs, focused, key) {
      f.a11yAttrs = attrs;
      f.a11yKey = key;
      f.a11yFocused = !!focused;
      if (f.el) FujuDomWeb.applyFieldA11yToElement(f, f.el);
    },

    applyFieldA11yToElement(f, el) {
      const attrs = f.a11yAttrs || {};
      FujuDomWeb.applyAttrs(el, el.__fujuA11yAttrs || {}, attrs);
      el.__fujuA11yAttrs = attrs;
      FujuDomWeb.setAttr(el, 'data-fuju-a11y-id', f.a11yKey || null);
      FujuDomWeb.setAttr(el, 'data-fuju-focused', f.a11yFocused ? 'true' : null);
    },

    a11yBounds(el, node) {
      const b = node.bounds || [0, 0, 0, 0];
      const style = el.style;
      const left = b[0] + 'px', topPx = b[1] + 'px', width = Math.max(1, b[2]) + 'px', height = Math.max(1, b[3]) + 'px';
      if (style.left !== left) style.left = left;
      if (style.top !== topPx) style.top = topPx;
      if (style.width !== width) style.width = width;
      if (style.height !== height) style.height = height;
    },

    a11yUpdate(w, el, node, top) {
      FujuDomWeb.applyAttrs(el, el.__fujuAttrs, node.attrs || {});
      el.__fujuAttrs = node.attrs || {};

      if (node.text !== undefined && node.text !== null) {
        if (!el.__fujuText) {
          el.__fujuText = document.createTextNode('');
          el.insertBefore(el.__fujuText, el.firstChild);
        }
        if (el.__fujuText.data !== node.text) el.__fujuText.data = node.text;
      } else if (el.__fujuText) {
        el.__fujuText.remove();
        el.__fujuText = null;
      }

      if (node.value !== undefined) {
        el.__fujuValue = node.value;
        if (el.value !== node.value) el.value = node.value;
      }
      if (node.checked !== undefined) {
        el.checked = !!node.checked;
        el.indeterminate = !!node.indeterminate;
      }

      FujuDomWeb.a11yBounds(el, node);

      el.__fujuClick = !!node.click;
      el.__fujuFocus = !!node.focus;
      el.__fujuSetValue = !!node.setValue;
      // Out of the page's tab order: Fuju moves the focus. Only what can take it is focusable.
      const tag = el.__fujuTag;
      const focusable = node.field === undefined && (top || node.focus || tag === 'button' || tag === 'input');
      if (focusable) {
        if (el.getAttribute('tabindex') !== '-1') el.setAttribute('tabindex', '-1');
      } else if (el.hasAttribute('tabindex')) {
        el.removeAttribute('tabindex');
      }

      if (node.field !== undefined) {
        const f = FujuDomWeb.fields.get(node.field);
        if (f && !f.disposed) {
          FujuDomWeb.applyFieldA11y(f, node.fieldAttrs || {}, node.focused, FujuDomWeb.a11yKey(w, node));
          w.a11ySeenFields.add(f.id);
          if (node.focused) w.a11yNextFocusedField = f;
        }
      } else if (node.focused) {
        if (!el.hasAttribute('data-fuju-focused')) el.setAttribute('data-fuju-focused', 'true');
        w.a11yNextFocused = el;
      }
      if (!node.focused && el.hasAttribute('data-fuju-focused')) el.removeAttribute('data-fuju-focused');
    },

    a11yReconcile(w, node, seen, top) {
      const key = FujuDomWeb.a11yKey(w, node);
      seen.add(key);
      let el = w.a11yNodes.get(key);
      if (el && (el.__fujuTag !== (node.tag || 'div') || el.__fujuType !== (node.type || '') ||
          el.__fujuField !== (node.field === undefined ? -1 : node.field))) {
        w.a11yStale.push(el); // its children move to the new element below; it goes once the focus is placed
        el = null;
      }
      if (!el) {
        el = FujuDomWeb.a11yCreate(w, node);
        w.a11yNodes.set(key, el);
      }
      FujuDomWeb.a11yUpdate(w, el, node, top);
      const children = [];
      if (node.children) {
        for (const child of node.children) children.push(FujuDomWeb.a11yReconcile(w, child, seen, false));
      }
      FujuDomWeb.a11yOrder(el, children);
      return el;
    },

    // Puts an element's children in order after its text, moving the others around the one that holds the focus:
    // moving that one would take the focus away.
    a11yOrder(parent, children) {
      let ref = parent.__fujuText ? parent.__fujuText.nextSibling : parent.firstChild;
      const focused = document.activeElement;
      for (const el of children) {
        if (ref === el) {
          ref = el.nextSibling;
          continue;
        }
        if (el.parentNode === parent && focused && el.contains(focused)) {
          const after = el.nextSibling;
          for (let n = ref; n && n !== el;) {
            const next = n.nextSibling;
            parent.insertBefore(n, after);
            n = next;
          }
          ref = el.nextSibling;
          continue;
        }
        parent.insertBefore(el, ref);
      }
      // What follows the last child is no longer in the tree; it goes when the focus is placed.
    },

    // An announcement goes into a live region the mirror keeps: a region added with its text is not announced.
    a11yAnnounce(w, root, announce) {
      if (!announce) return;
      const key = FujuDomWeb.a11yKey(w, announce);
      if (w.a11yAnnounced === key) return;
      w.a11yAnnounced = key;
      const live = announce.live === 'assertive' ? 'assertive' : 'polite';
      w.a11yLive = w.a11yLive || {};
      let region = w.a11yLive[live];
      if (!region) {
        region = document.createElement('div');
        region.setAttribute('aria-live', live);
        region.setAttribute('aria-atomic', 'true');
        region.style.cssText = 'position:absolute;left:0;top:0;width:1px;height:1px;overflow:hidden;';
        root.appendChild(region);
        w.a11yLive[live] = region;
      }
      region.lang = announce.lang || '';
      region.textContent = '';
      setTimeout(() => { if (region.isConnected) region.textContent = announce.text || ''; }, 50);
    },

    // keepFocus: the tree's focus is older than the page's (a served page's), which stays.
    a11ySync(w, data, keepFocus) {
      let root = w.a11yRoot;
      if (!root) {
        root = w.a11yRoot = FujuDomWeb.createA11yRoot(w);
        w.a11yNodes = new Map();
      }
      const hadFocus = FujuDomWeb.windowOwnsFocus(w);
      const seen = new Set();
      w.a11yStale = [];
      w.a11yNextFocused = null;
      w.a11yNextFocusedField = null;
      w.a11ySeenFields = new Set();
      const top = FujuDomWeb.a11yReconcile(w, data, seen, true);
      if (root.firstChild !== top) root.insertBefore(top, root.firstChild);
      w.a11yWindow = top;
      w.a11yFocusedField = w.a11yNextFocusedField;
      w.a11yFocused = w.a11yNextFocused || (w.a11yFocusedField ? null : top);
      // The fields of the window that no element of the tree is any longer lose what the mirror gave them.
      for (const f of FujuDomWeb.fields.values()) {
        if (f.rootWindowId === w.id && !w.a11ySeenFields.has(f.id) && (f.a11yAttrs || f.a11yKey)) FujuDomWeb.applyFieldA11y(f, null, false, null);
      }
      // The focus moves before anything is removed, so that it never falls to the page's body.
      if (hadFocus && !keepFocus) FujuDomWeb.focusInput(w);
      for (const el of w.a11yStale) el.remove();
      w.a11yStale = [];
      for (const [key, el] of w.a11yNodes) {
        if (!seen.has(key)) {
          el.remove();
          w.a11yNodes.delete(key);
        }
      }
      if (hadFocus && !FujuDomWeb.windowOwnsFocus(w)) FujuDomWeb.focusInput(w, w.a11yFocusedField);
      FujuDomWeb.a11yAnnounce(w, root, data.announce);
      const active = document.activeElement;
      if (active === w.input || active === w.password) FujuDomWeb.exposeHiddenInput(w, active);
      // In an inactive web view focus() can change activeElement without a blur event.
      // Do not leave a second text box exposed after focus moves to the mirror.
      FujuDomWeb.hideInactiveInput(w.input);
      FujuDomWeb.hideInactiveInput(w.password);
    },

    a11yDestroy(w) {
      w.a11ySnapshot = null;
      if (!w.a11yRoot) return;
      const hadFocus = w.a11yRoot.contains(document.activeElement);
      w.a11yRoot.remove();
      w.a11yRoot = null;
      w.a11yNodes = new Map();
      w.a11yFocused = null;
      w.a11yFocusedField = null;
      w.a11yWindow = null;
      w.a11yLive = null;
      for (const f of FujuDomWeb.fields.values()) {
        if (f.rootWindowId === w.id) FujuDomWeb.applyFieldA11y(f, null, false, null);
      }
      if (hadFocus && !w.closed) FujuDomWeb.focusInput(w);
    },

    files: new Map(),
    nextFile: 1,
    fileRequests: new Set(),
    fileDatabase: null,

    // The page only sees the type during hover. Capture the list before drop returns, and keep the
    // File objects local until the application asks for the list and then opens an individual file.
    enableDrop(id) {
      const w = FujuDomWeb.windows.get(id) || FujuDomWeb.popups.get(id);
      if (!w || w.closed || w.drag) return;
      const drag = w.drag = { depth: 0, sequence: 0, effect: 0 };
      const send = (e, phase) => {
        const transfer = e.dataTransfer;
        const [x, y] = FujuDomWeb.position(w, e);
        const modifiers = FujuDomWeb.modifiers(e);
        const copy = transfer && /^(all|uninitialized|copy|copyLink|copyMove)$/.test(transfer.effectAllowed);
        const files = phase === 3 && copy ? Array.from(transfer.files) : [];
        if (phase === 0) {
          drag.sequence = drag.sequence === 2147483647 ? 1 : drag.sequence + 1;
          drag.effect = 1;
        }
        const sequence = drag.sequence;
        const effect = FujuDomWeb.deliver(() => {
          if (w.closed) return 0;
          const batch = files.length ? FujuDomWeb.keepFile(files) : 0;
          return FujuDomWeb.call(FujuDomWeb.DROP, id, phase, x, y, copy ? 1 : 0, modifiers, batch, sequence);
        });
        if (transfer && phase !== 2) transfer.dropEffect = copy && effect === 1 ? 'copy' : 'none';
      };
      const handle = (e) => {
        // When moving between children, dragenter on the next comes before dragleave on the last.
        if (e.type === 'dragleave') {
          if (drag.depth && --drag.depth === 0) send(e, 2);
          return;
        }
        if (!e.dataTransfer || !e.dataTransfer.types.includes('Files')) return;
        e.preventDefault();
        if (e.type === 'dragenter') {
          if (++drag.depth === 1) send(e, 0);
        } else {
          if (!drag.depth) { drag.depth = 1; send(e, 0); }
          if (e.type === 'drop') { drag.depth = 0; send(e, 3); }
          else send(e, 1);
        }
      };
      for (const type of ['dragenter', 'dragover', 'dragleave', 'drop']) w.element.addEventListener(type, handle);
    },

    readDrop(request, batch) {
      const files = FujuDomWeb.files.get(batch);
      FujuDomWeb.fileTask(request, () => {
        if (!Array.isArray(files)) throw new DOMException('The drop is no longer available.', 'NotFoundError');
        FujuDomWeb.fileItems(request, files);
      });
    },

    keepFile(value) {
      const id = FujuDomWeb.nextFile++;
      FujuDomWeb.files.set(id, value);
      return id;
    },

    fileResult(request, status, make, drop) {
      FujuDomWeb.deliver(() => {
        if (!FujuDomWeb.fileRequests.delete(request)) {
          if (drop) drop();
          return;
        }
        let handle = 0, number = 0, text = '';
        if (make) ({ handle = 0, number = 0, text = '' } = make());
        if (text && !FujuDomWeb.writeStrings(text)) {
          status = -1;
          text = '';
        }
        FujuDomWeb.call(FujuDomWeb.FILE, request, status, handle, number, text.length);
      });
    },

    fileError(request, e) {
      const name = e && e.name;
      const status = name === 'NotAllowedError' || name === 'SecurityError' ? -2
        : name === 'NotFoundError' ? -3 : name === 'TypeMismatchError' ? -4 : -1;
      const message = String((e && e.message) || e || 'The file could not be used.');
      FujuDomWeb.fileResult(request, status, () => ({ text: message }));
    },

    fileItems(request, values) {
      FujuDomWeb.fileResult(request, 0, () => ({
        text: values.map((v) => (v.kind === 'directory' ? 'd' : v.kind === 'file' ? 'f' : 'b') + FujuDomWeb.keepFile(v) + '/' + v.name.replaceAll('\0', '')).join('\0'),
      }));
    },

    fileTask(request, step) {
      FujuDomWeb.fileRequests.add(request);
      Promise.resolve().then(step).catch((e) => FujuDomWeb.fileError(request, e));
    },

    fileHandle(id, kind) {
      const value = FujuDomWeb.files.get(id);
      if (!value || value.kind !== kind) throw new DOMException('The ' + kind + ' is no longer available.', 'NotFoundError');
      return value;
    },

    async permit(handle, mode) {
      if (!handle.queryPermission || (await handle.queryPermission({ mode })) === 'granted') return;
      if ((await handle.requestPermission({ mode })) !== 'granted') {
        throw new DOMException('The user did not allow access to ' + handle.name + '.', 'NotAllowedError');
      }
    },

    fileSettle(request, promise) {
      if (!request) {
        promise.catch(() => {});
        return;
      }
      FujuDomWeb.fileRequests.add(request);
      promise.then(() => FujuDomWeb.fileResult(request, 0), (e) => FujuDomWeb.fileError(request, e));
    },

    openFileDatabase(name) {
      if (!FujuDomWeb.fileDatabase) {
        FujuDomWeb.fileDatabase = new Promise((resolve, reject) => {
          const open = indexedDB.open(name, 1);
          open.onupgradeneeded = () => open.result.createObjectStore('handles');
          open.onsuccess = () => resolve(open.result);
          open.onerror = () => reject(open.error);
        });
        FujuDomWeb.fileDatabase.catch(() => { FujuDomWeb.fileDatabase = null; });
      }
      return FujuDomWeb.fileDatabase;
    },

    fileStore(database, mode, act) {
      return new Promise((resolve, reject) => {
        const transaction = database.transaction('handles', mode);
        const request = act(transaction.objectStore('handles'));
        transaction.oncomplete = () => resolve(request.result);
        transaction.onerror = () => reject(transaction.error);
        transaction.onabort = () => reject(transaction.error);
      });
    },

    rgbaCss(r, g, b, a) {
      if (a <= 0) return 'transparent';
      if (a >= 255) return 'rgb(' + r + ',' + g + ',' + b + ')';
      return 'rgba(' + r + ',' + g + ',' + b + ',' + (a / 255).toFixed(4) + ')';
    },

    rgbaUintCss(c) {
      const u = c >>> 0;
      return FujuDomWeb.rgbaCss((u >>> 24) & 255, (u >>> 16) & 255, (u >>> 8) & 255, u & 255);
    },

    updateFieldSelectionStyle(id, cssColor) {
      if (cssColor === null) FujuDomWeb.fieldStyleRules.delete(id);
      else FujuDomWeb.fieldStyleRules.set(id, cssColor);
      let el = FujuDomWeb.fieldStyleEl;
      if (!el && document.head) {
        el = document.createElement('style');
        el.id = 'fuju-field-styles';
        document.head.appendChild(el);
        FujuDomWeb.fieldStyleEl = el;
      }
      if (!el) return;
      let text = '';
      for (const [fid, color] of FujuDomWeb.fieldStyleRules) {
        text += '[data-fuju-field="' + fid + '"]::selection{background-color:' + color + ';}\n';
      }
      if (el.textContent !== text) el.textContent = text;
    },

    getFieldSelection(el) {
      let s = 0, e = 0;
      try {
        if (typeof el.selectionStart === 'number') s = el.selectionStart;
        if (typeof el.selectionEnd === 'number') e = el.selectionEnd;
      } catch (_) {
        const len = (el.value || '').length;
        return [len, len];
      }
      if (el.selectionDirection === 'backward') return [e, s];
      return [s, e];
    },

    createFieldElement(f, multiline) {
      const el = document.createElement(multiline ? 'textarea' : 'input');
      el.setAttribute('data-fuju-field', String(f.id));
      // The id the field's place in the accessibility mirror owns it by (aria-owns).
      el.id = 'fuju-field-' + f.id;
      el.__fujuKind = 'field';
      el.__fujuFieldId = f.id;
      el.__fujuRootWindowId = f.rootWindowId;
      el.setAttribute('autocomplete', 'off');
      el.setAttribute('autocorrect', 'off');
      el.setAttribute('autocapitalize', 'off');
      el.setAttribute('spellcheck', 'false');
      el.style.cssText = 'position:absolute;box-sizing:border-box;background:transparent;border:0;padding:0;margin:0;' +
        'outline:none;resize:none;pointer-events:auto;user-select:text;-webkit-user-select:text;' +
        (multiline ? 'overflow:auto;overscroll-behavior:contain;touch-action:pan-x pan-y;' : 'overflow:hidden;white-space:pre;');
      el.value = f.value;

      const on = (type, fn) => el.addEventListener(type, fn);
      on('keydown', (e) => {
        if (e.isComposing || e.keyCode === 229) return;
        const owner = FujuDomWeb.windows.get(f.rootWindowId);
        if (owner && !owner.closed) FujuDomWeb.key(owner, e, 0);
      });
      on('keyup', (e) => {
        if (!e.isComposing) {
          const owner = FujuDomWeb.windows.get(f.rootWindowId);
          if (owner && !owner.closed) FujuDomWeb.key(owner, e, 1);
        }
        FujuDomWeb.reportFieldSelection(f);
      });
      // A composition is reported as it starts, as each change of the composed text, and as it ends; the core keeps
      // it out of the bound value and the undo history until then.
      on('compositionstart', () => {
        if (f.disposed || f.composing || f.cancelling) return;
        FujuDomWeb.reportFieldDiff(f);
        f.composing = true;
        FujuDomWeb.deliver(() => FujuDomWeb.call(FujuDomWeb.TEXT_FIELD, f.id, 3, 1, 0, 0));
      });
      on('input', () => { if (!f.cancelling) FujuDomWeb.reportFieldDiff(f); });
      on('compositionend', () => FujuDomWeb.endFieldComposition(f));
      // The application takes pastes in this field: it hears of the paste in place of the browser's own, and reads what
      // the event carried.
      on('paste', (e) => {
        if (!f.reportsPaste || f.disposed || f.composing) return;
        e.preventDefault();
        FujuDomWeb.reportFieldDiff(f);
        FujuDomWeb.rememberPaste(e);
        FujuDomWeb.deliver(() => FujuDomWeb.call(FujuDomWeb.TEXT_FIELD, f.id, 4, 0, 0, 0));
      });
      on('select', () => FujuDomWeb.reportFieldSelection(f));
      on('mouseup', () => FujuDomWeb.reportFieldSelection(f));
      on('focus', () => {
        if (FujuDomWeb.applyingFrame || f.disposed) return;
        const owner = FujuDomWeb.windows.get(f.rootWindowId);
        if (owner && !owner.closed) FujuDomWeb.setFocus(owner, document.hasFocus());
        if (!f.suppressFocus) {
          f.focused = true;
          FujuDomWeb.deliver(() => {
            if (!FujuDomWeb.call(FujuDomWeb.TEXT_FIELD, f.id, 2, 1, 0, 0)) FujuDomWeb.setFieldFocused(f.id, false);
          });
        }
      });
      on('blur', () => {
        if (FujuDomWeb.applyingFrame || f.disposed) return;
        // A composition the blur cut short ends here if the browser did not end it first.
        FujuDomWeb.endFieldComposition(f);
        // The window's loss of focus comes first: the core then keeps the field focused for when the window is back.
        const owner = FujuDomWeb.windows.get(f.rootWindowId);
        if (owner && !owner.closed && !document.hasFocus()) FujuDomWeb.setFocus(owner, false);
        if (!f.suppressFocus) {
          f.focused = false;
          FujuDomWeb.deliver(() => FujuDomWeb.call(FujuDomWeb.TEXT_FIELD, f.id, 2, 0, 0, 0));
        }
        queueMicrotask(() => {
          const owner = FujuDomWeb.windows.get(f.rootWindowId);
          if (owner && !owner.closed && !FujuDomWeb.windowOwnsFocus(owner)) FujuDomWeb.setFocus(owner, false);
        });
      });
      return el;
    },

    // Reports what the field holds at the end of its composition, then the end itself.
    endFieldComposition(f) {
      if (f.disposed || !f.composing) return;
      FujuDomWeb.reportFieldDiff(f);
      f.composing = false;
      FujuDomWeb.deliver(() => FujuDomWeb.call(FujuDomWeb.TEXT_FIELD, f.id, 3, 0, 0, 0));
    },

    // The call answers whether the application took the edit. Where it changed or refused it, it has set the field's text
    // during the call; an edit it refused without doing so is undone here, unless the field has been edited since.
    reportFieldDiff(f) {
      if (f.disposed || f.suppressSelection) return;
      const el = f.el;
      const oldVal = f.value;
      const newVal = el.value;
      if (oldVal !== newVal) {
        let prefix = 0;
        const minLen = Math.min(oldVal.length, newVal.length);
        while (prefix < minLen && oldVal.charCodeAt(prefix) === newVal.charCodeAt(prefix)) prefix++;
        let suffix = 0;
        const maxSuffix = minLen - prefix;
        while (suffix < maxSuffix && oldVal.charCodeAt(oldVal.length - 1 - suffix) === newVal.charCodeAt(newVal.length - 1 - suffix)) suffix++;
        const removedLen = oldVal.length - prefix - suffix;
        const inserted = newVal.slice(prefix, newVal.length - suffix);
        f.value = newVal;
        const [anchor, caret] = FujuDomWeb.getFieldSelection(el);
        const oldStart = f.selStart, oldEnd = f.selEnd;
        f.selStart = anchor;
        f.selEnd = caret;
        // The text is written to the scratch buffer when the call is made: a call queued behind another must not find
        // it overwritten.
        FujuDomWeb.deliver(() => {
          if (!FujuDomWeb.writeStrings(inserted)) return;
          if (!FujuDomWeb.call(FujuDomWeb.TEXT_FIELD, f.id, 0, prefix, removedLen, inserted.length) && f.value === newVal) {
            FujuDomWeb.setFieldText(f.id, oldVal);
            FujuDomWeb.setFieldSelection(f.id, oldStart, oldEnd);
          }
        });
        const expectedCaret = prefix + inserted.length;
        if (!f.composing && (anchor !== expectedCaret || caret !== expectedCaret)) {
          // A selection of a text the application has replaced since says nothing of the new one.
          FujuDomWeb.deliver(() => { if (f.value === newVal) FujuDomWeb.call(FujuDomWeb.TEXT_FIELD, f.id, 1, anchor, caret, 0); });
        }
      } else {
        FujuDomWeb.reportFieldSelection(f);
      }
    },

    reportFieldSelection(f) {
      if (f.disposed || f.suppressSelection || f.composing || FujuDomWeb.applyingFrame || !f.el || !f.el.isConnected) return;
      const [anchor, caret] = FujuDomWeb.getFieldSelection(f.el);
      if (anchor === f.selStart && caret === f.selEnd) return;
      f.selStart = anchor;
      f.selEnd = caret;
      FujuDomWeb.deliver(() => FujuDomWeb.call(FujuDomWeb.TEXT_FIELD, f.id, 1, anchor, caret, 0));
    },

    // Moves the focus off a field that stops taking it (Fuju focused something else, or the field is going away or was
    // disabled) straight to its window (the mirror of what Fuju focused, or the window's mirror until the mirror says
    // what that is), so that the window never reports a loss of focus in between.
    // The core ends a composition it takes the focus from (and commits what was composed): the browser's, which the
    // blur ends, is neither reported nor echoed back.
    handFocusToWindow(f) {
      if (!f.el || document.activeElement !== f.el) return;
      const owner = FujuDomWeb.windows.get(f.rootWindowId);
      f.composing = false;
      f.suppressFocus = true;
      f.cancelling = true;
      try {
        if (owner && !owner.closed && !document.hidden) {
          FujuDomWeb.focusInput(owner, f);
          // Fuju's focus is another native field's (or is taken as it, until this frame's mirror says otherwise):
          // the window's element holds the focus, which the core then moves.
          if (document.activeElement === f.el) FujuDomWeb.focusWindowElement(owner);
        }
        if (document.activeElement === f.el) f.el.blur();
      } finally {
        f.cancelling = false;
        f.suppressFocus = false;
      }
    },

    setFieldSelectionDom(el, anchor, caret) {
      const len = (el.value || '').length;
      const a = Math.max(0, Math.min(len, anchor));
      const c = Math.max(0, Math.min(len, caret));
      const start = Math.min(a, c);
      const end = Math.max(a, c);
      const dir = c < a ? 'backward' : 'forward';
      try {
        if (typeof el.setSelectionRange === 'function' && (el.selectionStart !== start || el.selectionEnd !== end)) {
          el.setSelectionRange(start, end, dir);
        }
      } catch (_) { }
    },

    // The input type and keyboard of a field's purpose (TextInputPurpose). Only types that keep the selection API
    // (setSelectionRange, selectionStart) are used: an email or number field has none, so those stay text fields and
    // ask for their keyboard with inputmode.
    applyFieldPurpose(el, purpose) {
      if (el.tagName === 'INPUT') {
        const targetType = purpose === 2 ? 'password'
          : purpose === 4 ? 'tel'
          : purpose === 6 ? 'url'
          : purpose === 7 ? 'search'
          : 'text';
        if (el.type !== targetType) el.type = targetType;
      }
      el.setAttribute('inputmode', FujuDomWeb.INPUT_MODES[purpose] || 'text');
    },

    // ---- Native text fields: what the application asks of a field, in a WebAssembly page (fuju_domweb_textfield_*)
    // and in a page a desktop application serves (fuju_remote.js) alike ----

    // Field `id`, placed by the frames of surface `surfaceId` in window `rootWindowId`.
    createField(id, surfaceId, rootWindowId) {
      const f = {
        id,
        surfaceId,
        rootWindowId,
        isMultiline: false,
        el: null,
        value: '',
        selStart: 0,
        selEnd: 0,
        composing: false,
        suppressFocus: false,
        suppressSelection: false,
        pendingFocus: false,
        focused: false,
        disposed: false,
        a11yAttrs: null,
        a11yKey: null,
        a11yFocused: false,
      };
      f.el = FujuDomWeb.createFieldElement(f, false);
      FujuDomWeb.fields.set(id, f);
    },

    // The field's purpose (TextInputPurpose), flags (1 multiline, 2 wraps lines, 4 read-only, 8 enabled, 16 right to
    // left, 32 italic, 64 synthetic bold, 128 synthetic italic, 256 reports pastes, 512 autocorrect,
    // bits 10–12 return key), length limit (0: none), weight,
    // colours (0xRRGGBBAA), alignment (TextAlignment), font size and line height in CSS pixels, CSS family and language
    // ('' for none).
    updateField(id, purpose, flags, lengthLimit, weight, fgRgba, selRgba, caretRgba, alignment, fontSize, lineHeight, family, lang, letterSpacing, features, variations) {
      const f = FujuDomWeb.fields.get(id);
      if (!f || f.disposed) return;
      const isMultiline = (flags & 1) !== 0;
      const wrapsLines = (flags & 2) !== 0;
      const isReadOnly = (flags & 4) !== 0;
      const isEnabled = (flags & 8) !== 0;
      const isRtl = (flags & 16) !== 0;
      const italic = (flags & 32) !== 0;
      const synBold = (flags & 64) !== 0;
      const synItalic = (flags & 128) !== 0;
      f.reportsPaste = (flags & 256) !== 0;

      if (isMultiline !== f.isMultiline) {
        const oldEl = f.el;
        const wasFocused = document.activeElement === oldEl;
        const [a, c] = oldEl ? FujuDomWeb.getFieldSelection(oldEl) : [f.selStart, f.selEnd];
        f.isMultiline = isMultiline;
        const newEl = FujuDomWeb.createFieldElement(f, isMultiline);
        FujuDomWeb.applyFieldA11yToElement(f, newEl);
        f.el = newEl;
        if (oldEl && oldEl.parentNode) oldEl.parentNode.replaceChild(newEl, oldEl);
        if (wasFocused) {
          f.suppressFocus = true;
          f.suppressSelection = true;
          newEl.focus({ preventScroll: true });
          FujuDomWeb.setFieldSelectionDom(newEl, a, c);
          f.suppressSelection = false;
          f.suppressFocus = false;
        }
      }

      const el = f.el;
      FujuDomWeb.applyFieldPurpose(el, purpose);
      const autocorrect = (flags & 512) !== 0;
      el.setAttribute('autocorrect', autocorrect ? 'on' : 'off');
      el.spellcheck = autocorrect;
      const key = ['', 'enter', 'go', 'search', 'send', 'next', 'done', 'previous'][(flags >> 10) & 7];
      if (key) el.setAttribute('enterkeyhint', key);
      else el.removeAttribute('enterkeyhint');
      if (isMultiline) {
        el.wrap = wrapsLines ? 'soft' : 'off';
        FujuDomWeb.setStyle(el, 'whiteSpace', wrapsLines ? 'pre-wrap' : 'pre');
      }
      el.readOnly = isReadOnly;
      if (!isEnabled) FujuDomWeb.handFocusToWindow(f);
      el.disabled = !isEnabled;
      if (lengthLimit > 0) el.maxLength = lengthLimit;
      else if (el.hasAttribute('maxlength')) el.removeAttribute('maxlength');
      el.dir = isRtl ? 'rtl' : 'ltr';

      const cssFamily = family || 'sans-serif';
      if (lang) {
        if (el.lang !== lang) el.lang = lang;
      } else if (el.hasAttribute('lang')) {
        el.removeAttribute('lang');
      }

      FujuDomWeb.setStyle(el, 'fontFamily', cssFamily);
      FujuDomWeb.setStyle(el, 'fontSize', fontSize + 'px');
      FujuDomWeb.setStyle(el, 'lineHeight', (lineHeight > 0 ? lineHeight : fontSize * 1.33) + 'px');
      FujuDomWeb.setStyle(el, 'fontWeight', String(weight));
      FujuDomWeb.setStyle(el, 'fontStyle', italic ? 'italic' : 'normal');
      const syn = (synBold && synItalic) ? 'weight style' : synBold ? 'weight' : synItalic ? 'style' : 'none';
      FujuDomWeb.setStyle(el, 'fontSynthesis', syn);
      FujuDomWeb.setStyle(el, 'fontOpticalSizing', 'none');
      FujuDomWeb.setStyle(el, 'fontFeatureSettings', features || 'normal');
      FujuDomWeb.setStyle(el, 'fontVariationSettings', variations || 'normal');
      FujuDomWeb.setStyle(el, 'letterSpacing', letterSpacing ? letterSpacing + 'px' : 'normal');
      FujuDomWeb.setStyle(el, 'color', FujuDomWeb.rgbaUintCss(fgRgba));
      FujuDomWeb.setStyle(el, 'caretColor', FujuDomWeb.rgbaUintCss(caretRgba));
      FujuDomWeb.setStyle(el, 'textAlign', alignment === 1 ? 'center' : alignment === 2 ? 'right' : alignment === 3 ? 'justify' : 'start');
      FujuDomWeb.updateFieldSelectionStyle(id, FujuDomWeb.rgbaUintCss(selRgba));
    },

    // Text the application sets, which reaches the element without being reported back.
    setFieldText(id, text) {
      const f = FujuDomWeb.fields.get(id);
      if (!f || f.disposed || !f.el) return;
      // Text set by the core ends a composition, and the core needs no report of it: the browser's is ended by taking
      // the focus away and giving it back, and what the browser commits as it ends is replaced by the text, not reported.
      const refocus = f.composing && document.activeElement === f.el;
      if (f.composing) FujuDomWeb.handFocusToWindow(f);
      f.composing = false;
      f.value = text;
      if (f.el.value !== text) {
        f.suppressSelection = true;
        f.el.value = text;
        f.suppressSelection = false;
      }
      if (refocus) {
        f.suppressFocus = true;
        f.suppressSelection = true;
        try {
          f.el.focus({ preventScroll: true });
          FujuDomWeb.setFieldSelectionDom(f.el, f.selStart, f.selEnd);
        } finally {
          f.suppressSelection = false;
          f.suppressFocus = false;
        }
      }
      // The browser has moved the caret, to the end mostly, and says so later: not the user's selection, which would keep
      // the application's, set right after its text, from the field.
      [f.selStart, f.selEnd] = FujuDomWeb.getFieldSelection(f.el);
    },

    setFieldSelection(id, anchor, caret) {
      const f = FujuDomWeb.fields.get(id);
      if (!f || f.disposed || !f.el) return;
      f.selStart = anchor;
      f.selEnd = caret;
      if (f.el.isConnected) {
        f.suppressSelection = true;
        FujuDomWeb.setFieldSelectionDom(f.el, anchor, caret);
        f.suppressSelection = false;
      }
    },

    // Gives the field the page's focus, or hands it to its window.
    setFieldFocused(id, focused) {
      const f = FujuDomWeb.fields.get(id);
      if (!f || f.disposed || !f.el) return;
      f.focused = focused;
      if (focused) {
        if (!f.el.isConnected) {
          f.pendingFocus = true;
          return;
        }
        f.pendingFocus = false;
        if (document.activeElement !== f.el) {
          f.suppressFocus = true;
          f.suppressSelection = true;
          f.el.focus({ preventScroll: true });
          FujuDomWeb.setFieldSelectionDom(f.el, f.selStart, f.selEnd);
          f.suppressSelection = false;
          f.suppressFocus = false;
        }
      } else {
        f.pendingFocus = false;
        FujuDomWeb.handFocusToWindow(f);
      }
    },

    destroyField(id) {
      const f = FujuDomWeb.fields.get(id);
      if (!f) return;
      FujuDomWeb.handFocusToWindow(f);
      f.disposed = true;
      f.pendingFocus = false;
      FujuDomWeb.fields.delete(id);
      FujuDomWeb.updateFieldSelectionStyle(id, null);
      if (f.el && f.el.parentNode) f.el.remove();
      f.el = null;
    },

    radiiCss(tl, tr, br, bl) {
      if (tl === 0 && tr === 0 && br === 0 && bl === 0) return '0px';
      return tl + 'px ' + tr + 'px ' + br + 'px ' + bl + 'px';
    },

    // Styles and attributes the reconciler writes are remembered on the element and compared there: reading a style
    // back from the element would make the browser serialise it, and it seldom reads back as written.
    setStyle(el, prop, value) {
      const cache = el.__fujuStyles || (el.__fujuStyles = Object.create(null));
      if (cache[prop] === value) return;
      cache[prop] = value;
      el.style[prop] = value;
    },

    setAttr(el, name, value) {
      const cache = el.__fujuAttrs || (el.__fujuAttrs = Object.create(null));
      if (cache[name] === value) return;
      cache[name] = value;
      if (value === null) el.removeAttribute(name);
      else el.setAttribute(name, value);
    },

    // 'clip' where the browser has it: unlike 'hidden' it makes no scroll container, so focusing a field inside cannot
    // scroll the content.
    overflowClip: null,
    clipValue() {
      if (FujuDomWeb.overflowClip === null) {
        FujuDomWeb.overflowClip = (typeof CSS !== 'undefined' && CSS.supports && CSS.supports('overflow', 'clip')) ? 'clip' : 'hidden';
      }
      return FujuDomWeb.overflowClip;
    },

    // Decodes `length` UTF-16 code units of `chars` (a Uint16Array) from `start`: a NUL character is part of the text,
    // not its end.
    utf16(chars, start, length) {
      if (length <= 0) return '';
      if (length <= 1024) return String.fromCharCode.apply(null, chars.subarray(start, start + length));
      let s = '';
      for (let i = 0; i < length; i += 1024) {
        s += String.fromCharCode.apply(null, chars.subarray(start + i, start + Math.min(length, i + 1024)));
      }
      return s;
    },

    dropNodeElement(w, el) {
      if (!el) return;
      if (el.__fujuNodeId) w.nodes.delete(el.__fujuNodeId);
      const children = el.children;
      for (let i = 0; i < children.length; i++) {
        FujuDomWeb.dropNodeElement(w, children[i]);
      }
    },

    pruneChildren(w, container, keepCount) {
      void w;
      while (container.children.length > keepCount) {
        const last = container.lastElementChild;
        if (!last) break;
        last.remove();
      }
    },

    // The base style of a text span. Kerning, ligatures and contextual alternates are on, as HarfRust shapes with
    // them; the browser neither picks an optical size nor resizes text on its own; tabs never reach a span. Glyphs
    // advance by the font's unhinted widths, as HarfRust's do: Chromium on Linux otherwise rounds each glyph's hinted
    // advance to a whole pixel, which moves the glyphs inside a span by several pixels from where HarfRust put them.
    TEXT_CSS: 'position:absolute;white-space:pre;line-height:0;width:max-content;pointer-events:none;' +
      'user-select:none;-webkit-user-select:none;font-kerning:normal;font-variant-ligatures:normal;' +
      'font-feature-settings:normal;font-optical-sizing:none;-webkit-text-size-adjust:100%;text-size-adjust:100%;' +
      'text-rendering:geometricPrecision;',

    // The distance from the top of a text span to its baseline, measured once per font and size with an empty
    // inline-block, which sits on the baseline.
    baselineProbe: null,
    baselineOffsetCache: new Map(),
    getBaselineOffset(cssFamily, weight, italic, fontSize, lang, variations) {
      const key = (italic ? '1|' : '0|') + weight + '|' + fontSize + '|' + lang + '|' + cssFamily + '|' + variations;
      let offset = FujuDomWeb.baselineOffsetCache.get(key);
      if (offset !== undefined) return offset;
      if (!document.body) return fontSize * 0.8;
      let probe = FujuDomWeb.baselineProbe;
      if (!probe || !probe.host.isConnected) {
        const host = document.createElement('div');
        host.setAttribute('aria-hidden', 'true');
        host.style.cssText = 'position:absolute;left:-10000px;top:0;width:0;height:0;overflow:hidden;visibility:hidden;pointer-events:none;';
        const span = document.createElement('span');
        span.style.cssText = FujuDomWeb.TEXT_CSS + 'left:0;top:0;';
        span.textContent = 'Hg';
        const mark = document.createElement('span');
        mark.style.cssText = 'display:inline-block;width:0;height:0;';
        span.appendChild(mark);
        host.appendChild(span);
        document.body.appendChild(host);
        probe = FujuDomWeb.baselineProbe = { host, span, mark };
      }
      const s = probe.span.style;
      s.fontFamily = cssFamily;
      s.fontSize = fontSize + 'px';
      s.fontWeight = String(weight);
      s.fontStyle = italic ? 'italic' : 'normal';
      s.fontVariationSettings = variations;
      if (lang) probe.span.lang = lang;
      else probe.span.removeAttribute('lang');
      offset = probe.mark.getBoundingClientRect().top - probe.span.getBoundingClientRect().top;
      if (!Number.isFinite(offset)) offset = fontSize * 0.8;
      if (FujuDomWeb.baselineOffsetCache.size >= 512) FujuDomWeb.baselineOffsetCache.clear();
      FujuDomWeb.baselineOffsetCache.set(key, offset);
      return offset;
    },

    // Text spans are made as wide as HarfRust laid them out. Each new span's width is measured after its frame, once
    // per content (and per set of loaded fonts): a span whose characters are each one glyph and do not join is spread
    // with letter-spacing, any other is scaled horizontally.
    fontEpoch: 0,
    widthCorrections: new Map(),
    measureQueue: [],

    queueMeasure(el) {
      if (!el.__fujuQueued) {
        el.__fujuQueued = true;
        FujuDomWeb.measureQueue.push(el);
      }
    },

    applyCorrection(el, correction) {
      if (correction && correction.ls !== undefined) {
        FujuDomWeb.setStyle(el, 'letterSpacing', correction.ls + 'px');
        FujuDomWeb.setStyle(el, 'paddingRight', '0px');
        FujuDomWeb.setStyle(el, 'transform', 'none');
      } else if (correction && correction.pad !== undefined) {
        FujuDomWeb.setStyle(el, 'letterSpacing', 'normal');
        FujuDomWeb.setStyle(el, 'paddingRight', correction.pad + 'px');
        FujuDomWeb.setStyle(el, 'transform', 'none');
      } else if (correction && correction.sx !== undefined) {
        FujuDomWeb.setStyle(el, 'letterSpacing', 'normal');
        FujuDomWeb.setStyle(el, 'paddingRight', '0px');
        FujuDomWeb.setStyle(el, 'transformOrigin', '0 0');
        FujuDomWeb.setStyle(el, 'transform', 'scaleX(' + correction.sx + ')');
      } else {
        FujuDomWeb.setStyle(el, 'letterSpacing', 'normal');
        FujuDomWeb.setStyle(el, 'paddingRight', '0px');
        FujuDomWeb.setStyle(el, 'transform', 'none');
      }
    },

    // Each span keeps the width the browser gave it before any correction (__fujuNatural), which the verification
    // scripts compare with HarfRust's.
    measureSpans() {
      const queue = FujuDomWeb.measureQueue;
      if (queue.length === 0) return;
      FujuDomWeb.measureQueue = [];
      const pending = [];
      for (const el of queue) {
        el.__fujuQueued = false;
        const info = el.__fujuText;
        if (!info || !el.isConnected || !(info.expected > 0)) continue;
        const key = FujuDomWeb.fontEpoch + '|' + el.__fujuKey;
        const known = FujuDomWeb.widthCorrections.get(key);
        if (known !== undefined) {
          el.__fujuNatural = known.natural;
          FujuDomWeb.applyCorrection(el, known.correction);
          continue;
        }
        FujuDomWeb.applyCorrection(el, null);
        pending.push(el, key);
      }
      if (pending.length === 0) return;
      // The used width, which no transform around the span (a node shown scaled) changes.
      const widths = [];
      for (let i = 0; i < pending.length; i += 2) {
        widths.push(parseFloat(getComputedStyle(pending[i]).width));
      }
      for (let i = 0; i < pending.length; i += 2) {
        const el = pending[i];
        const natural = widths[i >> 1];
        if (!(natural > 0)) continue;
        const info = el.__fujuText;
        const diff = info.expected - natural;
        let correction = null;
        if (Math.abs(diff) > 0.1) {
          // A cluster of synthetic bold that letter-spacing would break apart (a ligature) keeps its glyphs and is
          // made wider after them: it is one cluster, so nothing inside it moves.
          correction = info.safe && info.chars > 0
            ? { ls: diff / info.chars }
            : info.cluster && diff > 0
              ? { pad: diff }
              : { sx: Math.min(2, Math.max(0.5, info.expected / natural)) };
        }
        if (FujuDomWeb.widthCorrections.size >= 4096) FujuDomWeb.widthCorrections.clear();
        FujuDomWeb.widthCorrections.set(pending[i + 1], { natural, correction });
        el.__fujuNatural = natural;
        FujuDomWeb.applyCorrection(el, correction);
      }
    },

    // A font finished loading: spans already shown are measured again and put back on their baselines.
    fontsChanged() {
      FujuDomWeb.fontEpoch++;
      FujuDomWeb.widthCorrections.clear();
      FujuDomWeb.baselineOffsetCache.clear();
      const surfaces = [...FujuDomWeb.windows.values(), ...FujuDomWeb.popups.values()];
      for (const w of surfaces) {
        if (w.closed || !w.surface) continue;
        for (const el of w.surface.querySelectorAll('.fuju-text')) {
          const b = el.__fujuBaseline;
          if (b) {
            const offset = FujuDomWeb.getBaselineOffset(b.family, b.weight, b.italic, b.size, b.lang, b.variations);
            FujuDomWeb.setStyle(el, 'top', (b.y - offset) + 'px');
          }
          FujuDomWeb.queueMeasure(el);
        }
      }
      FujuDomWeb.measureSpans();
      for (const w of surfaces) if (!w.closed && w.composites) FujuDomWeb.composeLayers(w);
    },

    reconcileElement(parentFrame, kind, tag, isSvg) {
      const parent = parentFrame.el;
      const existing = parent.children[parentFrame.cursor];
      if (existing && existing.__fujuKind === kind) {
        parentFrame.cursor++;
        return existing;
      }
      const el = isSvg
        ? document.createElementNS('http://www.w3.org/2000/svg', tag)
        : document.createElement(tag);
      el.__fujuKind = kind;
      if (kind !== 'node' && kind !== 'clip' && kind !== 'clip-path' && kind !== 'layer' && kind !== 'transform' && kind !== 'field') {
        el.setAttribute('aria-hidden', 'true');
      }
      if (existing) {
        if (existing.__fujuKind === 'node' || existing.__fujuKind === 'field') parent.insertBefore(el, existing);
        else parent.replaceChild(el, existing);
      } else {
        parent.appendChild(el);
      }
      parentFrame.cursor++;
      return el;
    },

    reconcileNodeElement(w, parentFrame, id) {
      const parent = parentFrame.el;
      const existing = parent.children[parentFrame.cursor];
      let el = w.nodes.get(id);
      if (!el) {
        el = document.createElement('div');
        el.className = 'fuju-node';
        el.__fujuKind = 'node';
        el.__fujuNodeId = id;
        el.style.cssText = 'position:absolute;overflow:visible;pointer-events:none;user-select:none;-webkit-user-select:none;';
        w.nodes.set(id, el);
      }
      if (existing !== el) {
        if (existing) parent.insertBefore(el, existing);
        else parent.appendChild(el);
      }
      parentFrame.cursor++;
      return el;
    },

    // Applies one frame and returns whether it could: `opsLength` bytes of operations at `opsStart` in `bytes` (a
    // Uint8Array), and the frame's strings, `chars` (a Uint16Array). A frame that throws part way leaves the surface as it
    // got: the failure is logged once, and every frame is refused until one that starts with a reset, which the sink
    // sends next.
    applyFrame(surfaceId, bytes, opsStart, opsLength, chars) {
      const w = FujuDomWeb.windows.get(surfaceId) || FujuDomWeb.popups.get(surfaceId);
      if (!w || w.closed || !w.surface || opsLength <= 0) return true;
      if (w.needsReset && bytes[opsStart] !== FujuDomWeb.OP_RESET) return false;
      if (!w.nodes) {
        w.nodes = new Map();
        w.nodes.set(0, w.surface);
      }

      const prevActive = document.activeElement;
      const restoreNativeField = FujuDomWeb.isNativeFieldTarget(prevActive) && w.element && w.element.contains(prevActive);
      const prevField = restoreNativeField ? FujuDomWeb.fields.get(prevActive.__fujuFieldId) : null;
      const prevSelStart = restoreNativeField && typeof prevActive.selectionStart === 'number' ? prevActive.selectionStart : null;
      const prevSelEnd = restoreNativeField && typeof prevActive.selectionEnd === 'number' ? prevActive.selectionEnd : null;

      let applied = false;
      FujuDomWeb.applyingFrame = true;
      try {
        FujuDomWeb.readFrame(w, bytes, opsStart, opsLength, chars);
        applied = true;
        w.needsReset = false;
      } catch (e) {
        w.needsReset = true;
        if (!w.frameErrorLogged) {
          w.frameErrorLogged = true;
          console.error('Fuju: a frame could not be applied; the window is painted again in full.', e);
        }
      } finally {
        FujuDomWeb.applyingFrame = false;
      }

      if (applied) FujuDomWeb.measureSpans();

      if (restoreNativeField && prevActive.isConnected && document.activeElement !== prevActive) {
        if (prevField) prevField.suppressFocus = true;
        if (prevField) prevField.suppressSelection = true;
        prevActive.focus({ preventScroll: true });
        if (prevSelStart !== null && prevSelEnd !== null && typeof prevActive.setSelectionRange === 'function') {
          try { prevActive.setSelectionRange(prevSelStart, prevSelEnd); } catch (_) { }
        }
        if (prevField) prevField.suppressSelection = false;
        if (prevField) prevField.suppressFocus = false;
      }
      return applied;
    },

    // Reads a frame the way DomPaintSink writes it (Presentation/DomPaintSink.cs); anything else throws.
    readFrame(w, bytes, opsStart, opsLength, chars) {
      const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
      const end = opsStart + opsLength;
      let p = opsStart;
      if (opsStart < 0 || end > bytes.length) throw new Error('Frame out of range');
      const stringChars = chars.length;
      const readString = (offset, length) => {
        if (length === 0) return '';
        if (length < 0 || offset < 0 || offset + length > stringChars) throw new Error('Frame string out of range');
        return FujuDomWeb.utf16(chars, offset, length);
      };
      // An affine map, as SVG's matrix(a b c d e f).
      const readMatrix = () => {
        const m = [];
        for (let i = 0; i < 6; i++) { m.push(dv.getFloat32(p, true)); p += 4; }
        return m;
      };
      const readStops = () => {
        const count = dv.getInt32(p, true); p += 4;
        if (count <= 0 || p + count * 8 > end) throw new Error('Bad gradient stops');
        const stops = [];
        for (let i = 0; i < count; i++) {
          stops.push([dv.getFloat32(p, true), bytes[p + 4], bytes[p + 5], bytes[p + 6], bytes[p + 7]]);
          p += 8;
        }
        return stops;
      };
      const clip = FujuDomWeb.clipValue();

      // A kept frame is a node whose own elements stay as they are: only the nodes begun inside it are visited.
      const stack = [{ el: w.surface, cursor: 0, ox: 0, oy: 0, kept: false }];
      const stats = { bytes: opsLength, chars: stringChars, begun: 0, kept: 0, retained: 0, contentOps: 0 };

      while (p < end) {
        const op = bytes[p++];
        const top = stack[stack.length - 1];
        if (top.kept && op !== FujuDomWeb.OP_BEGIN_NODE && op !== FujuDomWeb.OP_KEEP_NODE && op !== FujuDomWeb.OP_END_NODE &&
            op !== FujuDomWeb.OP_DROP_NODE && op !== FujuDomWeb.OP_RELEASE_BITMAP && op !== FujuDomWeb.OP_RELEASE_GLYPH_IMAGE &&
            op !== FujuDomWeb.OP_DEFINE_GLYPH_IMAGE) {
          throw new Error('Frame op ' + op + ' inside a kept node');
        }
        if (op >= FujuDomWeb.OP_FILL_QUAD && op !== FujuDomWeb.OP_DROP_NODE && op !== FujuDomWeb.OP_RELEASE_BITMAP &&
            op !== FujuDomWeb.OP_RELEASE_GLYPH_IMAGE && op !== FujuDomWeb.OP_DEFINE_GLYPH_IMAGE && op !== FujuDomWeb.OP_KEEP_NODE) {
          stats.contentOps++;
        }
        switch (op) {
        case FujuDomWeb.OP_RESET: {
          w.surface.replaceChildren();
          w.nodes.clear();
          w.nodes.set(0, w.surface);
          if (w.glyphImages) w.glyphImages.clear();
          stack.length = 1;
          top.cursor = 0;
          break;
        }
        case FujuDomWeb.OP_FRAME_CLEAR: {
          const r = bytes[p++], g = bytes[p++], b = bytes[p++], a = bytes[p++];
          FujuDomWeb.setStyle(w.surface, 'backgroundColor', FujuDomWeb.rgbaCss(r, g, b, a));
          break;
        }
        case FujuDomWeb.OP_BEGIN_NODE: {
          const id = dv.getInt32(p, true); p += 4;
          const x = dv.getFloat32(p, true); p += 4;
          const y = dv.getFloat32(p, true); p += 4;
          const width = dv.getFloat32(p, true); p += 4;
          const height = dv.getFloat32(p, true); p += 4;
          const testOff = dv.getInt32(p, true); p += 4;
          const testLen = dv.getInt32(p, true); p += 4;
          stats.begun++;
          // In a kept node the child is where it was; elsewhere it is placed at the parent's cursor.
          const el = top.kept ? FujuDomWeb.knownNode(w, id) : FujuDomWeb.reconcileNodeElement(w, top, id);
          if (!top.kept) {
            FujuDomWeb.setStyle(el, 'left', (x - top.ox) + 'px');
            FujuDomWeb.setStyle(el, 'top', (y - top.oy) + 'px');
          }
          FujuDomWeb.setStyle(el, 'width', width + 'px');
          FujuDomWeb.setStyle(el, 'height', height + 'px');
          FujuDomWeb.setAttr(el, 'data-fuju-testid', testLen > 0 ? readString(testOff, testLen) : null);
          stack.push({ el, cursor: 0, ox: 0, oy: 0, kept: false });
          break;
        }
        case FujuDomWeb.OP_KEEP_NODE: {
          const id = dv.getInt32(p, true); p += 4;
          const x = dv.getFloat32(p, true); p += 4;
          const y = dv.getFloat32(p, true); p += 4;
          stats.kept++;
          const el = top.kept ? FujuDomWeb.knownNode(w, id) : FujuDomWeb.reconcileNodeElement(w, top, id);
          if (!top.kept) {
            if (!w.nodes.has(id) || !el.__fujuPainted) throw new Error('Kept node ' + id + ' is unknown');
            FujuDomWeb.setStyle(el, 'left', (x - top.ox) + 'px');
            FujuDomWeb.setStyle(el, 'top', (y - top.oy) + 'px');
          }
          stack.push({ el, cursor: 0, ox: 0, oy: 0, kept: true });
          break;
        }
        case FujuDomWeb.OP_END_NODE: {
          if (stack.length <= 1) throw new Error('EndNode without a node');
          const finished = stack.pop();
          if (!finished.kept) {
            FujuDomWeb.pruneChildren(w, finished.el, finished.cursor);
            finished.el.__fujuPainted = true;
          }
          break;
        }
        case FujuDomWeb.OP_RETAIN_NODE: {
          const id = dv.getInt32(p, true); p += 4;
          const x = dv.getFloat32(p, true); p += 4;
          const y = dv.getFloat32(p, true); p += 4;
          if (!w.nodes.has(id)) throw new Error('Retained node ' + id + ' is unknown');
          stats.retained++;
          const el = FujuDomWeb.reconcileNodeElement(w, top, id);
          FujuDomWeb.setStyle(el, 'left', (x - top.ox) + 'px');
          FujuDomWeb.setStyle(el, 'top', (y - top.oy) + 'px');
          break;
        }
        case FujuDomWeb.OP_DROP_NODE: {
          const id = dv.getInt32(p, true); p += 4;
          const dropped = w.nodes.get(id);
          if (dropped) {
            FujuDomWeb.dropNodeElement(w, dropped);
            dropped.remove();
          }
          break;
        }
        case FujuDomWeb.OP_FILL_QUAD: {
          const x = dv.getFloat32(p, true); p += 4;
          const y = dv.getFloat32(p, true); p += 4;
          const width = dv.getFloat32(p, true); p += 4;
          const height = dv.getFloat32(p, true); p += 4;
          const bgR = bytes[p++], bgG = bytes[p++], bgB = bytes[p++], bgA = bytes[p++];
          const bdR = bytes[p++], bdG = bytes[p++], bdB = bytes[p++], bdA = bytes[p++];
          const bwL = dv.getFloat32(p, true); p += 4;
          const bwT = dv.getFloat32(p, true); p += 4;
          const bwR = dv.getFloat32(p, true); p += 4;
          const bwB = dv.getFloat32(p, true); p += 4;
          const rTL = dv.getFloat32(p, true); p += 4;
          const rTR = dv.getFloat32(p, true); p += 4;
          const rBR = dv.getFloat32(p, true); p += 4;
          const rBL = dv.getFloat32(p, true); p += 4;

          const el = FujuDomWeb.reconcileElement(top, 'quad', 'div', false);
          if (!el.__fujuStyled) {
            el.className = 'fuju-quad';
            el.style.cssText = 'position:absolute;box-sizing:border-box;pointer-events:none;user-select:none;-webkit-user-select:none;';
            el.__fujuStyled = true;
          }
          FujuDomWeb.setStyle(el, 'left', (x - top.ox) + 'px');
          FujuDomWeb.setStyle(el, 'top', (y - top.oy) + 'px');
          FujuDomWeb.setStyle(el, 'width', width + 'px');
          FujuDomWeb.setStyle(el, 'height', height + 'px');
          FujuDomWeb.setStyle(el, 'backgroundColor', FujuDomWeb.rgbaCss(bgR, bgG, bgB, bgA));
          if (bdA > 0 && (bwL > 0 || bwT > 0 || bwR > 0 || bwB > 0)) {
            FujuDomWeb.setStyle(el, 'borderStyle', 'solid');
            FujuDomWeb.setStyle(el, 'borderColor', FujuDomWeb.rgbaCss(bdR, bdG, bdB, bdA));
            FujuDomWeb.setStyle(el, 'borderWidth', bwT + 'px ' + bwR + 'px ' + bwB + 'px ' + bwL + 'px');
          } else {
            FujuDomWeb.setStyle(el, 'borderStyle', 'none');
            FujuDomWeb.setStyle(el, 'borderWidth', '0px');
          }
          FujuDomWeb.setStyle(el, 'borderRadius', FujuDomWeb.radiiCss(rTL, rTR, rBR, rBL));
          break;
        }
        case FujuDomWeb.OP_DRAW_SHADOW: {
          const x = dv.getFloat32(p, true); p += 4;
          const y = dv.getFloat32(p, true); p += 4;
          const width = dv.getFloat32(p, true); p += 4;
          const height = dv.getFloat32(p, true); p += 4;
          const rTL = dv.getFloat32(p, true); p += 4;
          const rTR = dv.getFloat32(p, true); p += 4;
          const rBR = dv.getFloat32(p, true); p += 4;
          const rBL = dv.getFloat32(p, true); p += 4;
          const offX = dv.getFloat32(p, true); p += 4;
          const offY = dv.getFloat32(p, true); p += 4;
          const blur = dv.getFloat32(p, true); p += 4;
          const spread = dv.getFloat32(p, true); p += 4;
          const r = bytes[p++], g = bytes[p++], b = bytes[p++], a = bytes[p++];
          const inset = bytes[p++] !== 0;

          const el = FujuDomWeb.reconcileElement(top, 'shadow', 'div', false);
          if (!el.__fujuStyled) {
            el.className = 'fuju-shadow';
            el.style.cssText = 'position:absolute;background:transparent;pointer-events:none;user-select:none;-webkit-user-select:none;';
            el.__fujuStyled = true;
          }
          FujuDomWeb.setStyle(el, 'left', (x - top.ox) + 'px');
          FujuDomWeb.setStyle(el, 'top', (y - top.oy) + 'px');
          FujuDomWeb.setStyle(el, 'width', width + 'px');
          FujuDomWeb.setStyle(el, 'height', height + 'px');
          FujuDomWeb.setStyle(el, 'borderRadius', FujuDomWeb.radiiCss(rTL, rTR, rBR, rBL));
          el.__fujuShadow = { inset, offX, offY, blur, spread, color: FujuDomWeb.rgbaCss(r, g, b, a) };
          FujuDomWeb.setStyle(el, 'boxShadow', (inset ? 'inset ' : '') + offX + 'px ' + offY + 'px ' + blur + 'px ' + spread + 'px ' + FujuDomWeb.rgbaCss(r, g, b, a));
          break;
        }
        case FujuDomWeb.OP_DRAW_UNDERLINE: {
          const x = dv.getFloat32(p, true); p += 4;
          const y = dv.getFloat32(p, true); p += 4;
          const width = dv.getFloat32(p, true); p += 4;
          const height = dv.getFloat32(p, true); p += 4;
          const r = bytes[p++], g = bytes[p++], b = bytes[p++], a = bytes[p++];
          const wavy = bytes[p++] !== 0;
          const colorCss = FujuDomWeb.rgbaCss(r, g, b, a);
          if (!wavy) {
            const el = FujuDomWeb.reconcileElement(top, 'underline', 'div', false);
            if (!el.__fujuStyled) {
              el.className = 'fuju-underline';
              el.style.cssText = 'position:absolute;pointer-events:none;user-select:none;-webkit-user-select:none;';
              el.__fujuStyled = true;
            }
            FujuDomWeb.setStyle(el, 'left', (x - top.ox) + 'px');
            FujuDomWeb.setStyle(el, 'top', (y - top.oy) + 'px');
            FujuDomWeb.setStyle(el, 'width', width + 'px');
            FujuDomWeb.setStyle(el, 'height', Math.max(1, height) + 'px');
            FujuDomWeb.setStyle(el, 'backgroundColor', colorCss);
          } else {
            const svg = FujuDomWeb.reconcileElement(top, 'underline-wavy', 'svg', true);
            if (!svg.__fujuStyled) {
              svg.setAttribute('class', 'fuju-underline-wavy');
              svg.style.cssText = 'position:absolute;overflow:visible;pointer-events:none;';
              const path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
              path.setAttribute('fill', 'none');
              svg.appendChild(path);
              svg.__fujuPath = path;
              svg.__fujuStyled = true;
            }
            const strokeW = Math.max(1, height * 0.55);
            const waveH = Math.max(3, height * 2);
            FujuDomWeb.setStyle(svg, 'left', (x - top.ox) + 'px');
            FujuDomWeb.setStyle(svg, 'top', (y - top.oy - strokeW) + 'px');
            FujuDomWeb.setStyle(svg, 'width', width + 'px');
            FujuDomWeb.setStyle(svg, 'height', waveH + 'px');
            const path = svg.__fujuPath;
            const shape = width + '|' + height;
            if (svg.__fujuShape !== shape) {
              svg.__fujuShape = shape;
              const period = Math.max(4, waveH * 1.4);
              const half = period * 0.5;
              const amp = waveH * 0.4;
              const midY = waveH * 0.5;
              let d = 'M 0 ' + midY.toFixed(2);
              for (let cur = 0, step = 0; cur < width; cur += half, step++) {
                const next = Math.min(width, cur + half);
                const cpY = (step & 1) === 0 ? midY - amp : midY + amp;
                d += ' Q ' + ((cur + next) * 0.5).toFixed(2) + ' ' + cpY.toFixed(2) + ' ' + next.toFixed(2) + ' ' + midY.toFixed(2);
              }
              path.setAttribute('d', d);
            }
            FujuDomWeb.setAttr(path, 'stroke', colorCss);
            FujuDomWeb.setAttr(path, 'stroke-width', strokeW.toFixed(2));
          }
          break;
        }
        case FujuDomWeb.OP_PUSH_FADE_CLIP:
        case FujuDomWeb.OP_PUSH_CLIP: {
          const x = dv.getFloat32(p, true); p += 4;
          const y = dv.getFloat32(p, true); p += 4;
          const width = dv.getFloat32(p, true); p += 4;
          const height = dv.getFloat32(p, true); p += 4;
          const rTL = dv.getFloat32(p, true); p += 4;
          const rTR = dv.getFloat32(p, true); p += 4;
          const rBR = dv.getFloat32(p, true); p += 4;
          const rBL = dv.getFloat32(p, true); p += 4;
          const fade = op === FujuDomWeb.OP_PUSH_FADE_CLIP ? dv.getFloat32(p, true) : 0;
          if (op === FujuDomWeb.OP_PUSH_FADE_CLIP) p += 4;
          const el = FujuDomWeb.reconcileElement(top, 'clip', 'div', false);
          if (!el.__fujuStyled) {
            el.className = 'fuju-clip';
            el.style.cssText = 'position:absolute;pointer-events:none;overflow:' + clip + ';';
            el.__fujuStyled = true;
          }
          if (fade || el.__fujuFade) {
            const mask = fade ? 'linear-gradient(to ' + (fade > 0 ? 'right' : 'left') +
              ', black calc(100% - ' + Math.abs(fade) + 'px), transparent 100%)' : '';
            FujuDomWeb.setStyle(el, 'maskImage', mask);
            FujuDomWeb.setStyle(el, 'webkitMaskImage', mask);
            el.__fujuFade = fade;
          }
          FujuDomWeb.setStyle(el, 'left', (x - top.ox) + 'px');
          FujuDomWeb.setStyle(el, 'top', (y - top.oy) + 'px');
          FujuDomWeb.setStyle(el, 'width', width + 'px');
          FujuDomWeb.setStyle(el, 'height', height + 'px');
          FujuDomWeb.setStyle(el, 'borderRadius', FujuDomWeb.radiiCss(rTL, rTR, rBR, rBL));
          stack.push({ el, cursor: 0, ox: x, oy: y, kept: false });
          break;
        }
        // A path clip is an element as large as the path's bounds whose clip-path is an SVG clipPath (userSpaceOnUse:
        // its units are the element's pixels, from its top-left corner) holding the path's layers, each placed as a drawn
        // path is and filled by its own rule: it clips to their union, and to nothing without any. The clipPath's <svg> is the element's first child, before what the clip holds. A clip-path
        // makes the element a backdrop root: a backdrop blur inside blurs only what is inside.
        case FujuDomWeb.OP_PUSH_CLIP_PATH: {
          const x = dv.getFloat32(p, true); p += 4;
          const y = dv.getFloat32(p, true); p += 4;
          const width = dv.getFloat32(p, true); p += 4;
          const height = dv.getFloat32(p, true); p += 4;
          const layers = dv.getInt32(p, true); p += 4;
          const el = FujuDomWeb.reconcileElement(top, 'clip-path', 'div', false);
          if (!el.__fujuStyled) {
            const ns = 'http://www.w3.org/2000/svg';
            const id = 'fuju-clip-' + (++FujuDomWeb.nextClipId);
            el.className = 'fuju-clip-path';
            el.style.cssText = 'position:absolute;pointer-events:none;overflow:visible;clip-path:url(#' + id + ');';
            const svg = document.createElementNS(ns, 'svg');
            svg.setAttribute('aria-hidden', 'true');
            svg.style.cssText = 'position:absolute;width:0;height:0;overflow:hidden;';
            const clipPathEl = document.createElementNS(ns, 'clipPath');
            clipPathEl.setAttribute('id', id);
            clipPathEl.setAttribute('clipPathUnits', 'userSpaceOnUse');
            svg.appendChild(clipPathEl);
            el.appendChild(svg);
            el.__fujuClipPath = clipPathEl;
            el.__fujuStyled = true;
          }
          FujuDomWeb.setStyle(el, 'left', (x - top.ox) + 'px');
          FujuDomWeb.setStyle(el, 'top', (y - top.oy) + 'px');
          FujuDomWeb.setStyle(el, 'width', width + 'px');
          FujuDomWeb.setStyle(el, 'height', height + 'px');
          const clipPathEl = el.__fujuClipPath;
          for (let i = 0; i < layers; i++) {
            const pathKey = dv.getInt32(p, true); p += 4;
            const dOff = dv.getInt32(p, true); p += 4;
            const dLen = dv.getInt32(p, true); p += 4;
            const fillRule = bytes[p++] === 1 ? 'evenodd' : 'nonzero';
            const dx = dv.getFloat32(p, true) - x; p += 4;
            const dy = dv.getFloat32(p, true) - y; p += 4;
            const scale = dv.getFloat32(p, true); p += 4;
            const mirrorAxis = dv.getFloat32(p, true); p += 4;
            const pathEl = clipPathEl.children[i] ||
              clipPathEl.appendChild(document.createElementNS('http://www.w3.org/2000/svg', 'path'));
            pathEl.__fujuClip = { dx, dy, scale, mirrorAxis, fillRule };
            FujuDomWeb.setAttr(pathEl, 'transform', Number.isFinite(mirrorAxis)
              ? 'translate(' + (dx + 2 * mirrorAxis * scale) + ',' + dy + ') scale(' + (-scale) + ',' + scale + ')'
              : 'translate(' + dx + ',' + dy + ') scale(' + scale + ')');
            FujuDomWeb.setAttr(pathEl, 'clip-rule', fillRule);
            if (pathKey === 0 || pathEl.__fujuPathKey !== pathKey) {
              pathEl.__fujuPathKey = pathKey;
              FujuDomWeb.setAttr(pathEl, 'd', readString(dOff, dLen));
            }
          }
          while (clipPathEl.children.length > layers) clipPathEl.lastElementChild.remove();
          stack.push({ el, cursor: 1, ox: x, oy: y, kept: false });
          break;
        }
        case FujuDomWeb.OP_POP_CLIP:
        case FujuDomWeb.OP_POP_LAYER:
        case FujuDomWeb.OP_POP_TRANSFORM: {
          if (stack.length <= 1) throw new Error('Pop without a push');
          const finished = stack.pop();
          FujuDomWeb.pruneChildren(w, finished.el, finished.cursor);
          break;
        }
        case FujuDomWeb.OP_PUSH_LAYER: {
          const flags = bytes[p++];
          const opacity = dv.getFloat32(p, true); p += 4;
          const hasBounds = (flags & 1) !== 0;
          let x = top.ox, y = top.oy, width = 0, height = 0, rTL = 0, rTR = 0, rBR = 0, rBL = 0;
          if (hasBounds) {
            x = dv.getFloat32(p, true); p += 4;
            y = dv.getFloat32(p, true); p += 4;
            width = dv.getFloat32(p, true); p += 4;
            height = dv.getFloat32(p, true); p += 4;
            rTL = dv.getFloat32(p, true); p += 4;
            rTR = dv.getFloat32(p, true); p += 4;
            rBR = dv.getFloat32(p, true); p += 4;
            rBL = dv.getFloat32(p, true); p += 4;
          }
          let backdropBlur = 0, contentBlur = 0;
          if ((flags & 2) !== 0) { backdropBlur = dv.getFloat32(p, true); p += 4; }
          if ((flags & 4) !== 0) { contentBlur = dv.getFloat32(p, true); p += 4; }
          const blend = (flags & 8) !== 0 ? FujuDomWeb.BLEND_MODES[bytes[p++]] : 'normal';
          if (!blend) throw new Error('Unknown blend mode');

          const el = FujuDomWeb.reconcileElement(top, 'layer', 'div', false);
          const operator = (flags & 16) ? bytes[p++] : -1;
          if (operator > 11 && operator !== 255) throw new Error('Unknown layer operator');
          el.__fujuLayer = { operator, hasBounds, opacity, blend, contentBlur, backdropBlur };
          if (operator >= 0) (w.operators || (w.operators = new Set())).add(el);
          else if (w.operators) w.operators.delete(el);
          if (!el.__fujuStyled) {
            el.className = 'fuju-layer';
            el.style.cssText = 'position:absolute;pointer-events:none;isolation:isolate;';
            el.__fujuStyled = true;
          }
          if (hasBounds) {
            FujuDomWeb.setStyle(el, 'left', (x - top.ox) + 'px');
            FujuDomWeb.setStyle(el, 'top', (y - top.oy) + 'px');
            FujuDomWeb.setStyle(el, 'width', width + 'px');
            FujuDomWeb.setStyle(el, 'height', height + 'px');
            FujuDomWeb.setStyle(el, 'overflow', clip);
            FujuDomWeb.setStyle(el, 'borderRadius', FujuDomWeb.radiiCss(rTL, rTR, rBR, rBL));
          } else {
            FujuDomWeb.setStyle(el, 'left', '0px');
            FujuDomWeb.setStyle(el, 'top', '0px');
            FujuDomWeb.setStyle(el, 'width', contentBlur > 0 ? '100%' : '0px');
            FujuDomWeb.setStyle(el, 'height', contentBlur > 0 ? '100%' : '0px');
            FujuDomWeb.setStyle(el, 'overflow', 'visible');
            FujuDomWeb.setStyle(el, 'borderRadius', '0px');
          }
          FujuDomWeb.setStyle(el, 'opacity', opacity >= 1 ? '1' : opacity.toFixed(4));
          const bd = backdropBlur > 0 ? 'blur(' + backdropBlur.toFixed(2) + 'px)' : 'none';
          const ct = contentBlur > 0 ? 'blur(' + contentBlur.toFixed(2) + 'px)' : 'none';
          FujuDomWeb.setStyle(el, 'backdropFilter', bd);
          FujuDomWeb.setStyle(el, 'webkitBackdropFilter', bd);
          FujuDomWeb.setStyle(el, 'filter', ct);
          FujuDomWeb.setStyle(el, 'mixBlendMode', blend);
          stack.push({ el, cursor: 0, ox: hasBounds ? x : top.ox, oy: hasBounds ? y : top.oy, kept: false });
          break;
        }
        case FujuDomWeb.OP_PUSH_TRANSFORM: {
          const matrix = readMatrix();
          const el = FujuDomWeb.reconcileElement(top, 'transform', 'div', false);
          if (!el.__fujuStyled) {
            el.className = 'fuju-transform';
            el.style.cssText = 'position:absolute;left:0;top:0;width:0;height:0;overflow:visible;pointer-events:none;';
            el.__fujuStyled = true;
          }
          // The map is of the node's coordinates, whose origin is the node's corner.
          el.__fujuMap = { matrix, ox: top.ox, oy: top.oy };
          FujuDomWeb.setStyle(el, 'transformOrigin', (-top.ox) + 'px ' + (-top.oy) + 'px');
          FujuDomWeb.setStyle(el, 'transform', 'matrix(' + matrix.join(',') + ')');
          stack.push({ el, cursor: 0, ox: top.ox, oy: top.oy, kept: false });
          break;
        }
        case FujuDomWeb.OP_DRAW_GLYPH_SPAN: {
          const x = dv.getFloat32(p, true); p += 4;
          const baselineY = dv.getFloat32(p, true); p += 4;
          const fontSize = dv.getFloat32(p, true); p += 4;
          const expectedAdvance = dv.getFloat32(p, true); p += 4;
          const r = bytes[p++], g = bytes[p++], b = bytes[p++], a = bytes[p++];
          const flags = bytes[p++];
          const weight = dv.getInt32(p, true); p += 4;
          const famOff = dv.getInt32(p, true); p += 4;
          const famLen = dv.getInt32(p, true); p += 4;
          const langOff = dv.getInt32(p, true); p += 4;
          const langLen = dv.getInt32(p, true); p += 4;
          const txtOff = dv.getInt32(p, true); p += 4;
          const txtLen = dv.getInt32(p, true); p += 4;
          const featOff = dv.getInt32(p, true); p += 4;
          const featLen = dv.getInt32(p, true); p += 4;
          const varOff = dv.getInt32(p, true); p += 4;
          const varLen = dv.getInt32(p, true); p += 4;
          const opticalSize = bytes[p++] !== 0;
          const isStroke = (flags & 128) !== 0;
          let strokeWidth = 0, strokeJoin = 0, strokeBlur = 0;
          if (isStroke) {
            strokeWidth = dv.getFloat32(p, true); p += 4;
            strokeJoin = bytes[p++];
            strokeBlur = dv.getFloat32(p, true); p += 4;
          }

          const cssFamily = famLen > 0 ? readString(famOff, famLen) : 'sans-serif';
          const lang = readString(langOff, langLen);
          const text = readString(txtOff, txtLen);
          const features = featLen > 0 ? readString(featOff, featLen) : 'normal';
          let variations = varLen > 0 ? readString(varOff, varLen) : '';
          if (opticalSize) variations += (variations ? ', ' : '') + '"opsz" ' + fontSize;
          if (!variations) variations = 'normal';
          const rtl = (flags & 1) !== 0;
          const italic = (flags & 2) !== 0;

          const el = FujuDomWeb.reconcileElement(top, 'text', 'span', false);
          if (!el.__fujuStyled) {
            el.className = 'fuju-text';
            el.style.cssText = FujuDomWeb.TEXT_CSS;
            el.__fujuStyled = true;
          }
          const key = cssFamily + '|' + weight + '|' + flags + '|' + fontSize + '|' + lang + '|' + features + '|' + variations + '|' +
            expectedAdvance + '|' + text;
          if (el.__fujuKey !== key) {
            el.__fujuKey = key;
            const synBold = (flags & 4) !== 0;
            const synItalic = (flags & 8) !== 0;
            FujuDomWeb.setStyle(el, 'fontFamily', cssFamily);
            FujuDomWeb.setStyle(el, 'fontSize', fontSize + 'px');
            FujuDomWeb.setStyle(el, 'fontWeight', String(weight));
            FujuDomWeb.setStyle(el, 'fontStyle', italic ? 'italic' : 'normal');
            FujuDomWeb.setStyle(el, 'fontSynthesis', (synBold && synItalic) ? 'weight style' : synBold ? 'weight' : synItalic ? 'style' : 'none');
            FujuDomWeb.setStyle(el, 'fontFeatureSettings', features);
            FujuDomWeb.setStyle(el, 'fontVariationSettings', variations);
            FujuDomWeb.setStyle(el, 'direction', rtl ? 'rtl' : 'ltr');
            FujuDomWeb.setStyle(el, 'unicodeBidi', rtl ? 'bidi-override' : 'normal');
            FujuDomWeb.setAttr(el, 'lang', lang || null);
            if (el.textContent !== text) el.textContent = text;
            el.__fujuText = { expected: expectedAdvance, safe: (flags & 16) !== 0, chars: text.length, syntheticBold: synBold, browserFont: (flags & 32) !== 0, cluster: (flags & 64) !== 0 };
            FujuDomWeb.queueMeasure(el);
          }
          const offset = FujuDomWeb.getBaselineOffset(cssFamily, weight, italic, fontSize, lang, variations);
          const base = el.__fujuBaseline || (el.__fujuBaseline = {});
          base.family = cssFamily; base.weight = weight; base.italic = italic; base.size = fontSize; base.lang = lang; base.variations = variations; base.y = baselineY - top.oy;
          FujuDomWeb.setStyle(el, 'left', (x - top.ox) + 'px');
          FujuDomWeb.setStyle(el, 'top', (baselineY - top.oy - offset) + 'px');
          // A span fills its glyphs or strokes along their outlines, never both.
          FujuDomWeb.setStyle(el, 'color', isStroke ? 'transparent' : FujuDomWeb.rgbaCss(r, g, b, a));
          if (isStroke || el.__fujuStroked) {
            el.__fujuStroked = true;
            FujuDomWeb.setStyle(el, 'webkitTextStroke', isStroke ? strokeWidth + 'px ' + FujuDomWeb.rgbaCss(r, g, b, a) : '');
            FujuDomWeb.setStyle(el, 'strokeLinejoin', FujuDomWeb.LINE_JOINS[strokeJoin] || 'miter');
            FujuDomWeb.setStyle(el, 'filter', strokeBlur > 0 ? 'blur(' + strokeBlur + 'px)' : 'none');
          }
          // What HarfRust laid the span out as, for the verification scripts.
          el.__fujuAdvance = expectedAdvance;
          el.__fujuBaselineY = baselineY;
          el.__fujuStroke = isStroke ? { width: strokeWidth, color: FujuDomWeb.rgbaCss(r, g, b, a) } : null;
          break;
        }
        case FujuDomWeb.OP_DEFINE_GLYPH_IMAGE: {
          const id = dv.getInt32(p, true); p += 4;
          const pxW = dv.getInt32(p, true); p += 4;
          const pxH = dv.getInt32(p, true); p += 4;
          const byteLen = dv.getInt32(p, true); p += 4;
          if (pxW <= 0 || pxH <= 0 || byteLen !== pxW * pxH * 4 || p + byteLen > end) throw new Error('Bad glyph image ' + id);
          if (!w.glyphImages) w.glyphImages = new Map();
          w.glyphImages.set(id, new ImageData(new Uint8ClampedArray(bytes.slice(p, p + byteLen).buffer), pxW, pxH));
          p += byteLen;
          break;
        }
        case FujuDomWeb.OP_DRAW_GRADIENT_GLYPH_IMAGE:
        case FujuDomWeb.OP_DRAW_GLYPH_IMAGE: {
          const id = dv.getInt32(p, true); p += 4;
          const x = dv.getFloat32(p, true); p += 4;
          const y = dv.getFloat32(p, true); p += 4;
          const width = dv.getFloat32(p, true); p += 4;
          const height = dv.getFloat32(p, true); p += 4;
          const image = w.glyphImages && w.glyphImages.get(id);
          if (!image) throw new Error('Glyph image ' + id + ' is unknown');
          const el = FujuDomWeb.reconcileElement(top, 'glyph-image', 'canvas', false);
          if (!el.__fujuStyled) {
            el.className = 'fuju-glyph-image';
            el.style.cssText = 'position:absolute;pointer-events:none;user-select:none;-webkit-user-select:none;';
            el.__fujuStyled = true;
          }
          FujuDomWeb.setStyle(el, 'left', (x - top.ox) + 'px');
          FujuDomWeb.setStyle(el, 'top', (y - top.oy) + 'px');
          FujuDomWeb.setStyle(el, 'width', width + 'px');
          FujuDomWeb.setStyle(el, 'height', height + 'px');
          const gradient = op === FujuDomWeb.OP_DRAW_GRADIENT_GLYPH_IMAGE;
          if (gradient || el.__fujuGradient || el.__fujuImage !== image) {
            el.__fujuGradient = gradient;
            el.__fujuImage = image;
            if (el.width !== image.width) el.width = image.width;
            if (el.height !== image.height) el.height = image.height;
            const ctx = el.getContext('2d');
            if (ctx) ctx.putImageData(image, 0, 0);
            if (gradient) {
              const kind = bytes[p++];
              if (kind < 1 || kind > 4) throw new Error('Unknown glyph gradient ' + kind);
              const m = { cw: image.width, ch: image.height, opacity: 1, kind };
              if (kind === 1) {
                m.line = [dv.getFloat32(p, true), dv.getFloat32(p + 4, true), dv.getFloat32(p + 8, true), dv.getFloat32(p + 12, true)];
                p += 16;
              } else {
                m.matrix = readMatrix();
                if (kind === 3) {
                  m.focus = [dv.getFloat32(p, true), dv.getFloat32(p + 4, true), dv.getFloat32(p + 8, true)];
                  p += 12;
                } else if (kind === 4) {
                  m.startAngle = dv.getFloat32(p, true); m.endAngle = dv.getFloat32(p + 4, true); p += 8;
                }
              }
              m.stops = readStops();
              if (ctx) {
                const sx = image.width / width, sy = image.height / height;
                ctx.setTransform(sx, 0, 0, sy, -x * sx, -y * sy);
                FujuDomWeb.paintMask(ctx, m, null);
              }
            }
          }
          break;
        }
        case FujuDomWeb.OP_RELEASE_GLYPH_IMAGE: {
          const id = dv.getInt32(p, true); p += 4;
          if (w.glyphImages) w.glyphImages.delete(id);
          break;
        }
        case FujuDomWeb.OP_DRAW_PATH: {
          const pathKey = dv.getInt32(p, true); p += 4;
          const dOff = dv.getInt32(p, true); p += 4;
          const dLen = dv.getInt32(p, true); p += 4;
          const fillRule = bytes[p++] === 1 ? 'evenodd' : 'nonzero';
          const originX = dv.getFloat32(p, true); p += 4;
          const originY = dv.getFloat32(p, true); p += 4;
          const scale = dv.getFloat32(p, true); p += 4;
          const mirrorAxis = dv.getFloat32(p, true); p += 4;
          const brushKind = bytes[p++];
          const pathFlags = bytes[p++];
          const isStroke = (pathFlags & 1) !== 0;

          let strokeWidth = 0, strokeJoin = 'miter', strokeCap = 'butt', miterLimit = 4, dashOffset = 0;
          let dash = null;
          if (isStroke) {
            strokeWidth = dv.getFloat32(p, true); p += 4;
            strokeJoin = FujuDomWeb.LINE_JOINS[bytes[p++]] || 'miter';
            strokeCap = FujuDomWeb.LINE_CAPS[bytes[p++]] || 'butt';
            miterLimit = dv.getFloat32(p, true); p += 4;
            if ((pathFlags & 2) !== 0) {
              dashOffset = dv.getFloat32(p, true); p += 4;
              const count = dv.getInt32(p, true); p += 4;
              if (count < 0 || p + count * 4 > end) throw new Error('Bad dashes');
              dash = [];
              for (let i = 0; i < count; i++) { dash.push(dv.getFloat32(p, true)); p += 4; }
            }
          }
          let blur = 0;
          if ((pathFlags & 4) !== 0) { blur = dv.getFloat32(p, true); p += 4; }

          if (brushKind === 4 || brushKind === 5) {
            const paint = {
              fillRule, originX, originY, scale, mirrorAxis, isStroke, strokeWidth, strokeJoin, strokeCap, miterLimit, dash, dashOffset,
              matrix: readMatrix(), x: 0, y: 0, width: 0, height: 0, stops: null, startAngle: 0, endAngle: 0,
              sx: 0, sy: 0, sw: 0, sh: 0, wrapX: 0, wrapY: 0, nearest: false, opacity: 1, d: '',
            };
            paint.x = dv.getFloat32(p, true); p += 4;
            paint.y = dv.getFloat32(p, true); p += 4;
            paint.width = dv.getFloat32(p, true); p += 4;
            paint.height = dv.getFloat32(p, true); p += 4;
            let source = null;
            if (brushKind === 4) {
              paint.startAngle = dv.getFloat32(p, true); p += 4;
              paint.endAngle = dv.getFloat32(p, true); p += 4;
              paint.stops = readStops();
            } else {
              source = FujuDomWeb.bitmapCanvas(w, dv.getInt32(p, true)); p += 4;
              paint.sx = dv.getFloat32(p, true); p += 4;
              paint.sy = dv.getFloat32(p, true); p += 4;
              paint.sw = dv.getFloat32(p, true); p += 4;
              paint.sh = dv.getFloat32(p, true); p += 4;
              paint.wrapX = bytes[p++];
              paint.wrapY = bytes[p++];
              paint.nearest = bytes[p++] !== 0;
              paint.opacity = dv.getFloat32(p, true); p += 4;
            }
            paint.d = readString(dOff, dLen);
            FujuDomWeb.placePathCanvas(top, paint, source);
            break;
          }

          let solidCss = 'none';
          let line = null, matrix = null, focus = null, stops = null;
          if (brushKind === 0) {
            const r = bytes[p++], g = bytes[p++], b = bytes[p++], a = bytes[p++];
            solidCss = FujuDomWeb.rgbaCss(r, g, b, a);
          } else if (brushKind === 1) {
            line = [dv.getFloat32(p, true), dv.getFloat32(p + 4, true), dv.getFloat32(p + 8, true), dv.getFloat32(p + 12, true)]; p += 16;
            stops = readStops();
          } else if (brushKind === 2 || brushKind === 3) {
            matrix = readMatrix();
            if (brushKind === 3) { focus = [dv.getFloat32(p, true), dv.getFloat32(p + 4, true), dv.getFloat32(p + 8, true)]; p += 12; }
            stops = readStops();
          } else {
            throw new Error('Unknown brush ' + brushKind);
          }

          const svg = FujuDomWeb.reconcileElement(top, 'svg', 'svg', true);
          if (!svg.__fujuStyled) {
            const ns = 'http://www.w3.org/2000/svg';
            svg.setAttribute('class', 'fuju-svg');
            svg.style.cssText = 'position:absolute;width:1px;height:1px;overflow:visible;pointer-events:none;user-select:none;-webkit-user-select:none;';
            const gEl = document.createElementNS(ns, 'g');
            const pathEl = document.createElementNS(ns, 'path');
            gEl.appendChild(pathEl);
            svg.appendChild(gEl);
            svg.__fujuG = gEl;
            svg.__fujuPath = pathEl;
            svg.__fujuStyled = true;
          }
          FujuDomWeb.setStyle(svg, 'left', (originX - top.ox) + 'px');
          FujuDomWeb.setStyle(svg, 'top', (originY - top.oy) + 'px');

          svg.__fujuShape = { scale, mirrorAxis, solidCss, line, matrix, focus, stops, fillRule,
            isStroke, strokeWidth, strokeJoin, strokeCap, miterLimit, dash, dashOffset, blur };
          const gEl = svg.__fujuG;
          const pathEl = svg.__fujuPath;
          FujuDomWeb.setAttr(gEl, 'transform', Number.isFinite(mirrorAxis)
            ? 'translate(' + (2 * mirrorAxis * scale) + ',0) scale(' + (-scale) + ',' + scale + ')'
            : scale !== 1 ? 'scale(' + scale + ')' : null);

          let paintValue = solidCss;
          if (stops) {
            const ns = 'http://www.w3.org/2000/svg';
            if (!svg.__fujuGradId) svg.__fujuGradId = 'fuju-g-' + (++FujuDomWeb.nextGradId);
            let defs = svg.__fujuDefs;
            if (!defs) {
              defs = document.createElementNS(ns, 'defs');
              svg.insertBefore(defs, gEl);
              svg.__fujuDefs = defs;
            }
            const tag = brushKind === 1 ? 'linearGradient' : 'radialGradient';
            let grad = defs.firstChild;
            if (!grad || grad.tagName !== tag) {
              grad = document.createElementNS(ns, tag);
              grad.setAttribute('id', svg.__fujuGradId);
              grad.setAttribute('gradientUnits', 'userSpaceOnUse');
              defs.replaceChildren(grad);
            }
            if (line) {
              FujuDomWeb.setAttr(grad, 'x1', String(line[0]));
              FujuDomWeb.setAttr(grad, 'y1', String(line[1]));
              FujuDomWeb.setAttr(grad, 'x2', String(line[2]));
              FujuDomWeb.setAttr(grad, 'y2', String(line[3]));
            } else {
              FujuDomWeb.setAttr(grad, 'cx', '0');
              FujuDomWeb.setAttr(grad, 'cy', '0');
              FujuDomWeb.setAttr(grad, 'r', '1');
              FujuDomWeb.setAttr(grad, 'fx', focus ? String(focus[0]) : null);
              FujuDomWeb.setAttr(grad, 'fy', focus ? String(focus[1]) : null);
              FujuDomWeb.setAttr(grad, 'fr', focus ? String(focus[2]) : null);
              FujuDomWeb.setAttr(grad, 'gradientTransform', 'matrix(' + matrix.join(' ') + ')');
            }
            for (let s = 0; s < stops.length; s++) {
              let stopEl = grad.children[s];
              if (!stopEl) {
                stopEl = document.createElementNS(ns, 'stop');
                grad.appendChild(stopEl);
              }
              const st = stops[s];
              FujuDomWeb.setAttr(stopEl, 'offset', String(st[0]));
              FujuDomWeb.setAttr(stopEl, 'stop-color', 'rgb(' + st[1] + ',' + st[2] + ',' + st[3] + ')');
              FujuDomWeb.setAttr(stopEl, 'stop-opacity', (st[4] / 255).toFixed(4));
            }
            while (grad.children.length > stops.length) grad.lastElementChild.remove();
            paintValue = 'url(#' + svg.__fujuGradId + ')';
          } else if (svg.__fujuDefs) {
            svg.__fujuDefs.remove();
            svg.__fujuDefs = null;
          }

          // A path with a key is the same path wherever the key is: its data is read only when the key changes.
          if (pathKey === 0 || svg.__fujuPathKey !== pathKey) {
            svg.__fujuPathKey = pathKey;
            FujuDomWeb.setAttr(pathEl, 'd', readString(dOff, dLen));
          }
          if (isStroke) {
            FujuDomWeb.setAttr(pathEl, 'fill', 'none');
            FujuDomWeb.setAttr(pathEl, 'fill-rule', null);
            FujuDomWeb.setAttr(pathEl, 'stroke', paintValue);
            FujuDomWeb.setAttr(pathEl, 'stroke-width', String(strokeWidth));
            FujuDomWeb.setAttr(pathEl, 'stroke-linejoin', strokeJoin);
            FujuDomWeb.setAttr(pathEl, 'stroke-linecap', strokeCap);
            FujuDomWeb.setAttr(pathEl, 'stroke-miterlimit', String(miterLimit));
            FujuDomWeb.setAttr(pathEl, 'stroke-dasharray', dash ? dash.join(' ') : null);
            FujuDomWeb.setAttr(pathEl, 'stroke-dashoffset', dash && dashOffset !== 0 ? String(dashOffset) : null);
          } else {
            FujuDomWeb.setAttr(pathEl, 'fill', paintValue);
            FujuDomWeb.setAttr(pathEl, 'fill-rule', fillRule);
            FujuDomWeb.setAttr(pathEl, 'stroke', null);
            FujuDomWeb.setAttr(pathEl, 'stroke-width', null);
            FujuDomWeb.setAttr(pathEl, 'stroke-linejoin', null);
            FujuDomWeb.setAttr(pathEl, 'stroke-linecap', null);
            FujuDomWeb.setAttr(pathEl, 'stroke-miterlimit', null);
            FujuDomWeb.setAttr(pathEl, 'stroke-dasharray', null);
            FujuDomWeb.setAttr(pathEl, 'stroke-dashoffset', null);
          }
          FujuDomWeb.setStyle(svg, 'filter', blur > 0 ? 'blur(' + blur + 'px)' : 'none');
          break;
        }
        case FujuDomWeb.OP_DRAW_IMAGE: {
          const bitmapId = dv.getInt32(p, true); p += 4;
          const sx = dv.getFloat32(p, true); p += 4;
          const sy = dv.getFloat32(p, true); p += 4;
          const sw = dv.getFloat32(p, true); p += 4;
          const sh = dv.getFloat32(p, true); p += 4;
          const dx = dv.getFloat32(p, true); p += 4;
          const dy = dv.getFloat32(p, true); p += 4;
          const dw = dv.getFloat32(p, true); p += 4;
          const dh = dv.getFloat32(p, true); p += 4;
          const rTL = dv.getFloat32(p, true); p += 4;
          const rTR = dv.getFloat32(p, true); p += 4;
          const rBR = dv.getFloat32(p, true); p += 4;
          const rBL = dv.getFloat32(p, true); p += 4;
          const tR = bytes[p++], tG = bytes[p++], tB = bytes[p++], tA = bytes[p++];
          const nearest = bytes[p++] !== 0;

          const el = FujuDomWeb.reconcileElement(top, 'image', 'canvas', false);
          if (!el.__fujuStyled) {
            el.className = 'fuju-image';
            el.style.cssText = 'position:absolute;pointer-events:none;user-select:none;-webkit-user-select:none;';
            el.__fujuStyled = true;
          }
          const dpr = window.devicePixelRatio || 1;
          const cw = Math.max(1, Math.round(dw * dpr));
          const ch = Math.max(1, Math.round(dh * dpr));
          FujuDomWeb.setStyle(el, 'left', (dx - top.ox) + 'px');
          FujuDomWeb.setStyle(el, 'top', (dy - top.oy) + 'px');
          FujuDomWeb.setStyle(el, 'width', dw + 'px');
          FujuDomWeb.setStyle(el, 'height', dh + 'px');
          FujuDomWeb.setStyle(el, 'borderRadius', FujuDomWeb.radiiCss(rTL, rTR, rBR, rBL));
          FujuDomWeb.setStyle(el, 'imageRendering', nearest ? 'pixelated' : 'auto');
          FujuDomWeb.setStyle(el, 'opacity', tA >= 255 ? '1' : (tA / 255).toFixed(4));

          // The source canvas is part of the key: a bitmap id given out again is a new canvas. The canvas counts its
          // uploads, and an upload redraws the elements that show it.
          // The sink sends a bitmap's pixels before the frame that first draws it; a canvas made here is filled by them.
          const srcCanvas = FujuDomWeb.bitmapCanvas(w, bitmapId);
          el.__fujuImage = { sx, sy, sw, sh, cw, ch, tR, tG, tB, nearest };
          const imgKey = sx + '|' + sy + '|' + sw + '|' + sh + '|' + cw + '|' + ch + '|' + tR + '|' + tG + '|' + tB + '|' + (nearest ? 1 : 0);
          if (el.__fujuImgKey !== imgKey || el.__fujuSource !== srcCanvas || el.__fujuDrawn !== srcCanvas.__fujuUploads) {
            el.__fujuImgKey = imgKey;
            FujuDomWeb.useSource(el, srcCanvas);
            FujuDomWeb.drawImageElement(el);
          }
          break;
        }
        case FujuDomWeb.OP_RELEASE_BITMAP: {
          const bitmapId = dv.getInt32(p, true); p += 4;
          if (w.bitmaps) w.bitmaps.delete(bitmapId);
          break;
        }
        case FujuDomWeb.OP_PLACE_TEXT_FIELD: {
          const fieldId = dv.getInt32(p, true); p += 4;
          const x = dv.getFloat32(p, true); p += 4;
          const y = dv.getFloat32(p, true); p += 4;
          const width = dv.getFloat32(p, true); p += 4;
          const height = dv.getFloat32(p, true); p += 4;
          const f = FujuDomWeb.fields.get(fieldId);
          if (f && !f.disposed && f.el) {
            const parent = top.el;
            const existing = parent.children[top.cursor];
            if (existing !== f.el) {
              if (existing) parent.insertBefore(f.el, existing);
              else parent.appendChild(f.el);
            }
            top.cursor++;
            FujuDomWeb.setStyle(f.el, 'left', (x - top.ox) + 'px');
            FujuDomWeb.setStyle(f.el, 'top', (y - top.oy) + 'px');
            FujuDomWeb.setStyle(f.el, 'width', Math.max(1, width) + 'px');
            FujuDomWeb.setStyle(f.el, 'height', Math.max(1, height) + 'px');
            if (f.pendingFocus && f.el.isConnected && document.activeElement !== f.el) {
              f.pendingFocus = false;
              f.suppressFocus = true;
              f.suppressSelection = true;
              f.el.focus({ preventScroll: true });
              FujuDomWeb.setFieldSelectionDom(f.el, f.selStart, f.selEnd);
              f.suppressSelection = false;
              f.suppressFocus = false;
            }
          }
          break;
        }
        default:
          throw new Error('Unknown frame op ' + op + ' at ' + (p - 1 - opsStart));
        }
        if (p > end) throw new Error('Frame op ' + op + ' read past the end');
      }

      if (stack.length !== 1) throw new Error('Frame ended inside ' + (stack.length - 1) + ' pushes');
      FujuDomWeb.pruneChildren(w, w.surface, stack[0].cursor);
      if (w.operators || w.composites) FujuDomWeb.composeLayers(w);
      // What the last frame held, for the verification scripts: its size, and how many nodes were begun, kept and
      // retained, and how many ops drew or bracketed content.
      w.surface.__fujuFrameStats = stats;
      if (FujuDomWeb.frameLog) FujuDomWeb.frameLog.push(Object.assign({ surface: w.id }, stats));
    },

    // The canvas that holds bitmap `id`'s pixels; one made here is filled by their upload.
    bitmapCanvas(w, id) {
      if (!w.bitmaps) w.bitmaps = new Map();
      let canvas = w.bitmaps.get(id);
      if (!canvas) {
        canvas = document.createElement('canvas');
        w.bitmaps.set(id, canvas);
      }
      return canvas;
    },

    // Says which bitmap's canvas (or null) `el` draws from, so that new pixels draw it again.
    useSource(el, source) {
      const before = el.__fujuSource;
      if (before && before !== source && before.__fujuUsers) before.__fujuUsers.delete(el);
      el.__fujuSource = source;
      if (source) (source.__fujuUsers || (source.__fujuUsers = new Set())).add(el);
    },

    // CSS has no operation that replaces the backdrop with a mask. Only the nearest isolated layer
    // containing such an operation (or the surface when there is none) needs to be composed on a canvas.
    // Keep the DOM as the display list, including retained nodes and live image canvases. Native fields
    // and the accessibility mirror stay in place.
    composeLayers(w) {
      const roots = new Set();
      for (const op of w.operators) {
        let parent = op.parentNode, group = null;
        while (parent && parent !== w.surface) {
          if (!group && parent.__fujuLayer) group = parent;
          parent = parent.parentNode;
        }
        if (!parent) { w.operators.delete(op); continue; }
        roots.add(group || w.surface);
      }
      for (const root of roots) {
        for (let p = root.parentNode; p && p !== w.element; p = p.parentNode) {
          if (roots.has(p)) { roots.delete(root); break; }
        }
      }
      const old = w.composites;
      if (old) {
        for (const root of old.roots) {
          if (!roots.has(root)) {
            root.__fujuOutput?.remove();
            root.__fujuOutput = null;
          }
        }
      }
      const state = { roots, pool: old ? old.pool : [], hidden: new Set(), depth: 0, used: 0 };
      const background = w.surface.__fujuStyles?.backgroundColor || 'transparent';
      w.surface.style.backgroundColor = roots.has(w.surface) ? 'transparent' : background;
      for (const root of roots) {
        const style = root.__fujuStyles || {};
        // An unbounded layer has a zero-size DOM box. Its children may extend either way from its origin.
        const bounded = root.__fujuLayer?.hasBounds;
        const width = bounded ? parseFloat(style.width) : w.metrics.cssWidth;
        const height = bounded ? parseFloat(style.height) : w.metrics.cssHeight;
        const ratio = Math.min(window.devicePixelRatio || 1, 8192 / Math.max(1, width, height));
        let x = 0, y = 0;
        if (!bounded && root !== w.surface) {
          for (let p = root; p !== w.surface; p = p.parentNode) {
            x -= parseFloat(p.__fujuStyles?.left) || 0;
            y -= parseFloat(p.__fujuStyles?.top) || 0;
          }
        }
        let canvas = root.__fujuOutput;
        if (!canvas) {
          root.__fujuOutput = canvas = document.createElement('canvas');
          canvas.className = 'fuju-composite';
          canvas.setAttribute('aria-hidden', 'true');
          canvas.style.cssText = 'position:absolute;pointer-events:none;z-index:-1;';
        }
        const ctx = FujuDomWeb.compositeContext(canvas, Math.ceil(width * ratio), Math.ceil(height * ratio));
        canvas.style.left = x + 'px';
        canvas.style.top = y + 'px';
        canvas.style.width = canvas.width / ratio + 'px';
        canvas.style.height = canvas.height / ratio + 'px';
        ctx.setTransform(ratio, 0, 0, ratio, -x * ratio, -y * ratio);
        if (root === w.surface) {
          ctx.fillStyle = background;
          ctx.fillRect(0, 0, width, height);
        }
        FujuDomWeb.paintChildren(ctx, root, state);
        if (canvas.parentNode !== root) root.appendChild(canvas);
      }
      if (old) for (const el of old.hidden) if (!state.hidden.has(el)) el.style.visibility = '';
      state.pool.length = state.used;
      w.composites = roots.size ? state : null;
      if (!roots.size) w.operators = null;
    },

    compositeContext(canvas, width, height) {
      width = Math.max(1, width);
      height = Math.max(1, height);
      if (canvas.width !== width) canvas.width = width;
      if (canvas.height !== height) canvas.height = height;
      const ctx = canvas.getContext('2d');
      if (!ctx) throw new Error('A 2D canvas is required to composite layers');
      ctx.setTransform(1, 0, 0, 1, 0, 0);
      ctx.clearRect(0, 0, width, height);
      return ctx;
    },

    // One reusable surface per active nesting level, in device pixels.
    beginBuffer(state, width, height) {
      const i = state.depth++;
      const canvas = state.pool[i] || (state.pool[i] = document.createElement('canvas'));
      state.used = Math.max(state.used, state.depth);
      return FujuDomWeb.compositeContext(canvas, width, height);
    },

    roundedBox(width, height, style) {
      const path = new Path2D();
      const radii = (style.borderRadius || '0').split(' ').map((v) => Math.max(0, parseFloat(v)));
      path.roundRect(0, 0, width, height, radii);
      return path;
    },

    paintChildren(ctx, parent, state) {
      for (const el of parent.children) {
        const kind = el.__fujuKind;
        if (!kind || kind === 'field') continue;
        const s = el.__fujuStyles || {};
        const width = parseFloat(s.width) || 0, height = parseFloat(s.height) || 0;
        ctx.save();
        ctx.translate(parseFloat(s.left) || 0, parseFloat(s.top) || 0);
        if (kind === 'layer') {
          FujuDomWeb.paintLayer(ctx, el, state, width, height);
        } else if (kind === 'node' || kind === 'transform' || kind === 'clip' || kind === 'clip-path') {
          if (kind === 'transform') {
            const m = el.__fujuMap;
            ctx.translate(-m.ox, -m.oy);
            ctx.transform(...m.matrix);
            ctx.translate(m.ox, m.oy);
          } else if (kind === 'clip') {
            ctx.clip(FujuDomWeb.roundedBox(width, height, s));
          } else if (kind === 'clip-path') {
            const layers = el.__fujuClipPath.children;
            if (layers.length > 1) {
              FujuDomWeb.paintClipUnion(ctx, el, layers, state);
              ctx.restore();
              continue;
            }
            if (layers.length) FujuDomWeb.withClipLayer(ctx, layers[0], (path, rule) => ctx.clip(path, rule));
            else ctx.clip(new Path2D());
          }
          FujuDomWeb.paintChildren(ctx, el, state);
        } else {
          if (el.style.visibility !== 'hidden') el.style.visibility = 'hidden';
          state.hidden.add(el);
          FujuDomWeb.paintLeaf(ctx, el, kind, s, width, height, state);
        }
        ctx.restore();
      }
    },

    // Calls `use` with a path clip's layer and its fill rule, the context in the layer's units meanwhile.
    withClipLayer(ctx, pathEl, use) {
      const m = pathEl.__fujuClip, t = ctx.getTransform();
      ctx.translate(m.dx, m.dy);
      FujuDomWeb.pathTransform(ctx, m);
      use(new Path2D(pathEl.getAttribute('d')), m.fillRule);
      ctx.setTransform(t.a, t.b, t.c, t.d, t.e, t.f);
    },

    // A canvas clips by one path and one rule, which a union of layers with rules of their own is not. What the clip holds
    // is painted over the whole canvas, and what was there before is put back outside the layers.
    paintClipUnion(ctx, el, layers, state) {
      const t = ctx.getTransform(), width = ctx.canvas.width, height = ctx.canvas.height;
      const before = FujuDomWeb.beginBuffer(state, width, height);
      before.drawImage(ctx.canvas, 0, 0);
      const mask = FujuDomWeb.beginBuffer(state, width, height);
      mask.save();
      mask.setTransform(t.a, t.b, t.c, t.d, t.e, t.f);
      mask.fillStyle = '#000';
      for (const layer of layers) FujuDomWeb.withClipLayer(mask, layer, (path, rule) => mask.fill(path, rule));
      mask.restore();
      before.save();
      before.globalCompositeOperation = 'destination-out';
      before.drawImage(mask.canvas, 0, 0);
      before.restore();
      FujuDomWeb.paintChildren(ctx, el, state);
      ctx.setTransform(1, 0, 0, 1, 0, 0);
      ctx.globalCompositeOperation = 'destination-in';
      ctx.drawImage(mask.canvas, 0, 0);
      ctx.globalCompositeOperation = 'lighter';
      ctx.drawImage(before.canvas, 0, 0);
      state.depth -= 2;
    },

    pathTransform(ctx, m) {
      if (Number.isFinite(m.mirrorAxis)) ctx.transform(-m.scale, 0, 0, m.scale, 2 * m.mirrorAxis * m.scale, 0);
      else ctx.scale(m.scale, m.scale);
    },

    paintLeaf(ctx, el, kind, s, width, height, state) {
      if (s.filter && s.filter !== 'none') ctx.filter = s.filter;
      if (kind === 'quad' || kind === 'underline') {
        const box = FujuDomWeb.roundedBox(width, height, s);
        ctx.fillStyle = s.backgroundColor;
        ctx.fill(box);
        if (s.borderStyle === 'solid') {
          const [t, r, b, l] = s.borderWidth.split(' ').map(parseFloat);
          if (width > l + r && height > t + b) {
            const radius = s.borderRadius.split(' ').map(parseFloat);
            const inset = (i, x, y) => ({ x: Math.max(0, (radius[i] || 0) - x), y: Math.max(0, (radius[i] || 0) - y) });
            box.roundRect(l, t, width - l - r, height - t - b,
              [inset(0, l, t), inset(1, r, t), inset(2, r, b), inset(3, l, b)]);
          }
          ctx.fillStyle = s.borderColor;
          ctx.fill(box, 'evenodd');
        }
      } else if (kind === 'shadow') {
        const m = el.__fujuShadow, spread = m.inset ? -m.spread : m.spread;
        const box = FujuDomWeb.roundedBox(width, height, s);
        const pad = 4 * m.blur + Math.abs(m.offX) + Math.abs(m.offY) + Math.abs(spread) + 2;
        if (!m.inset) box.rect(-pad, -pad, width + 2 * pad, height + 2 * pad);
        ctx.clip(box, 'evenodd');
        const shadow = new Path2D();
        if (m.inset) shadow.rect(-pad, -pad, width + 2 * pad, height + 2 * pad);
        if (width + 2 * spread > 0 && height + 2 * spread > 0) {
          shadow.roundRect(m.offX - spread, m.offY - spread, width + 2 * spread, height + 2 * spread,
            s.borderRadius.split(' ').map((v) => Math.max(0, parseFloat(v) + spread)));
        }
        ctx.fillStyle = m.color;
        if (m.blur > 0) ctx.filter = 'blur(' + m.blur / 2 + 'px)';
        ctx.fill(shadow, 'evenodd');
      } else if (kind === 'image' || kind === 'path-canvas' || kind === 'glyph-image') {
        if (width <= 0 || height <= 0 || !el.width || !el.height) return;
        if (kind === 'image') {
          ctx.clip(FujuDomWeb.roundedBox(width, height, s));
          ctx.imageSmoothingEnabled = s.imageRendering !== 'pixelated';
          ctx.globalAlpha = Number(s.opacity);
        }
        ctx.drawImage(el, 0, 0, width, height);
      } else if (kind === 'underline-wavy') {
        const path = el.__fujuPath;
        ctx.strokeStyle = path.getAttribute('stroke');
        ctx.lineWidth = Number(path.getAttribute('stroke-width'));
        ctx.stroke(new Path2D(path.getAttribute('d')));
      } else if (kind === 'text') {
        const b = el.__fujuBaseline, stroke = el.__fujuStroke;
        const y = b.y - parseFloat(s.top);
        ctx.font = (b.italic ? 'italic ' : '') + b.weight + ' ' + b.size + 'px ' + b.family;
        ctx.textAlign = 'left';
        ctx.direction = s.direction;
        const natural = ctx.measureText(el.textContent).width;
        if (natural > 0 && el.__fujuAdvance > 0) ctx.scale(el.__fujuAdvance / natural, 1);
        if (stroke) {
          ctx.strokeStyle = stroke.color;
          ctx.lineWidth = stroke.width;
          ctx.lineJoin = s.strokeLinejoin;
          ctx.strokeText(el.textContent, 0, y);
        } else {
          ctx.fillStyle = s.color;
          ctx.fillText(el.textContent, 0, y);
        }
      } else if (kind === 'svg') {
        const m = el.__fujuShape, path = new Path2D(el.__fujuPath.getAttribute('d'));
        FujuDomWeb.pathTransform(ctx, m);
        if (!m.stops) {
          FujuDomWeb.paintShape(ctx, path, m, m.solidCss);
          return;
        }
        const t = ctx.getTransform(), cw = ctx.canvas.width, ch = ctx.canvas.height;
        const mask = FujuDomWeb.beginBuffer(state, cw, ch);
        mask.save();
        mask.setTransform(t.a, t.b, t.c, t.d, t.e, t.f);
        FujuDomWeb.paintShape(mask, path, m, '#000');
        FujuDomWeb.paintMask(mask, { ...m, kind: 3, cw, ch, opacity: 1 }, null);
        mask.restore();
        ctx.setTransform(1, 0, 0, 1, 0, 0);
        ctx.drawImage(mask.canvas, 0, 0);
        state.depth--;
      }
    },

    PORTER_DUFF: ['source-in', 'source-out', 'source-atop', 'destination-in', 'destination-out', 'destination-atop', 'xor'],

    paintLayer(ctx, el, state, width, height) {
      const m = el.__fujuLayer, t = ctx.getTransform();
      let x = 0, y = 0, right = ctx.canvas.width, bottom = ctx.canvas.height;
      if (m.hasBounds) {
        // Only the final replacement is clipped, so the edge's coverage is applied exactly once.
        ctx.clip(FujuDomWeb.roundedBox(width, height, el.__fujuStyles));
        x = Math.max(0, Math.floor(t.e + Math.min(0, t.a * width) + Math.min(0, t.c * height)));
        y = Math.max(0, Math.floor(t.f + Math.min(0, t.b * width) + Math.min(0, t.d * height)));
        right = Math.min(right, Math.ceil(t.e + Math.max(0, t.a * width) + Math.max(0, t.c * height)));
        bottom = Math.min(bottom, Math.ceil(t.f + Math.max(0, t.b * width) + Math.max(0, t.d * height)));
      }
      // Even a completely clipped layer needs to hide newly retained DOM leaves.
      const w = Math.max(1, right - x), h = Math.max(1, bottom - y);
      const src = FujuDomWeb.beginBuffer(state, w, h);
      src.save();
      const scale = Math.hypot(t.a, t.b);
      if (m.backdropBlur > 0) {
        src.filter = 'blur(' + m.backdropBlur * scale + 'px)';
        src.drawImage(ctx.canvas, -x, -y);
        src.filter = 'none';
      }
      src.setTransform(t.a, t.b, t.c, t.d, t.e - x, t.f - y);
      FujuDomWeb.paintChildren(src, el, state);
      src.restore();
      state.depth--;
      if (x >= right || y >= bottom || !m.opacity) return;
      ctx.setTransform(1, 0, 0, 1, 0, 0);
      if (m.contentBlur > 0) ctx.filter = 'blur(' + m.contentBlur * scale + 'px)';
      if (m.operator < 0) {
        ctx.globalAlpha = m.opacity;
        ctx.globalCompositeOperation = m.blend === 'normal' ? 'source-over' : m.blend === 'plus-lighter' ? 'lighter' : m.blend;
      } else if (m.opacity === 1 && m.operator < FujuDomWeb.PORTER_DUFF.length) {
        ctx.globalCompositeOperation = FujuDomWeb.PORTER_DUFF[m.operator];
      } else {
        // The canvas API has no luminance mattes, min/max or hard mix. globalAlpha would also fade the
        // source before applying an operator, whereas Fuju interpolates the result with the backdrop.
        const result = ctx.getImageData(x, y, w, h);
        FujuDomWeb.combinePixels(result.data, src.getImageData(0, 0, w, h).data, m.operator, m.opacity);
        src.putImageData(result, 0, 0);
        ctx.globalCompositeOperation = 'copy';
      }
      ctx.drawImage(src.canvas, x, y);
    },

    // ImageData is straight RGBA. Work in premultiplied colour, including luminance and opacity.
    combinePixels(dst, src, op, opacity) {
      for (let i = 0; i < dst.length; i += 4) {
        const sa = src[i + 3] / 255, da = dst[i + 3] / 255;
        let fs = 0, fd = 0;
        switch (op) {
          case 0: fs = da; break;
          case 1: fs = 1 - da; break;
          case 2: fs = da; fd = 1 - sa; break;
          case 3: fd = sa; break;
          case 4: fd = 1 - sa; break;
          case 5: fs = 1 - da; fd = sa; break;
          case 6: fs = 1 - da; fd = 1 - sa; break;
          case 7:
          case 8: {
            const luma = da * (0.2126 * dst[i] + 0.7152 * dst[i + 1] + 0.0722 * dst[i + 2]) / 255;
            fs = op === 7 ? luma : 1 - luma;
            break;
          }
        }
        let alpha = 0;
        for (let j = i + 3; j >= i; j--) {
          const isAlpha = j === i + 3;
          const s = isAlpha ? sa : src[j] * sa / 255, d = isAlpha ? da : dst[j] * da / 255;
          let value;
          if (op === 9) value = Math.max(s, d);
          else if (op === 10) value = Math.min(s, d);
          else if (op === 11) value = Math.min(s + d, 1);
          else if (op === 255) value = s * (1 - da) + d * (1 - sa) + (isAlpha || src[j] + dst[j] >= 255 ? sa * da : 0);
          else value = s * fs + d * fd;
          value = d + (value - d) * opacity;
          if (isAlpha) {
            alpha = value;
            dst[j] = alpha * 255;
          } else dst[j] = alpha > 0 ? value * 255 / alpha : 0;
        }
      }
    },

    // ---- Paths with a paint SVG has none for: a sweep gradient or a picture. ----

    // A canvas over the path's bounds, in device pixels, drawn again only when the paint, the path, the scale or the
    // picture's pixels change.
    placePathCanvas(top, m, source) {
      const el = FujuDomWeb.reconcileElement(top, 'path-canvas', 'canvas', false);
      if (!el.__fujuStyled) {
        el.className = 'fuju-path-canvas';
        el.style.cssText = 'position:absolute;pointer-events:none;user-select:none;-webkit-user-select:none;';
        el.__fujuStyled = true;
      }
      // The stroke's reach beyond the path, a pixel for the anti-aliased edge, and whole logical pixels, so that a path
      // that moves by one keeps its pixels.
      const reach = m.isStroke ? m.strokeWidth * m.scale / 2 * Math.max(m.strokeJoin === 'miter' ? m.miterLimit : 1, 1.5) : 0;
      const left = Math.floor(m.x - reach) - 1, right = Math.ceil(m.x + m.width + reach) + 1;
      const upper = Math.floor(m.y - reach) - 1, lower = Math.ceil(m.y + m.height + reach) + 1;
      m.left = left;
      m.upper = upper;
      m.ratio = Math.min(window.devicePixelRatio || 1, 8192 / (right - left), 8192 / (lower - upper));
      m.cw = Math.max(1, Math.round((right - left) * m.ratio));
      m.ch = Math.max(1, Math.round((lower - upper) * m.ratio));
      FujuDomWeb.setStyle(el, 'left', (left - top.ox) + 'px');
      FujuDomWeb.setStyle(el, 'top', (upper - top.oy) + 'px');
      FujuDomWeb.setStyle(el, 'width', (right - left) + 'px');
      FujuDomWeb.setStyle(el, 'height', (lower - upper) + 'px');
      const key = [m.cw, m.ch, m.originX - left, m.originY - upper, m.scale, m.mirrorAxis, m.fillRule, m.isStroke, m.strokeWidth, m.strokeJoin,
        m.strokeCap, m.miterLimit, m.dashOffset, m.dash, m.matrix, m.startAngle, m.endAngle, m.stops, m.sx, m.sy, m.sw, m.sh, m.wrapX, m.wrapY,
        m.nearest, m.opacity, m.d].join('|');
      if (el.__fujuPaintKey === key && el.__fujuSource === source && (!source || el.__fujuDrawn === source.__fujuUploads)) return;
      el.__fujuPaintKey = key;
      el.__fujuPaint = m;
      FujuDomWeb.useSource(el, source);
      FujuDomWeb.drawPathCanvas(el);
    },

    // The shape first, opaque, then the paint where the shape is: the paint has a map of its own, which must not bend
    // the stroke.
    drawPathCanvas(el) {
      const m = el.__fujuPaint, source = el.__fujuSource;
      if (source) el.__fujuDrawn = source.__fujuUploads;
      if (el.width !== m.cw) el.width = m.cw;
      if (el.height !== m.ch) el.height = m.ch;
      const ctx = el.getContext('2d');
      if (!ctx) return;
      ctx.setTransform(1, 0, 0, 1, 0, 0);
      ctx.globalCompositeOperation = 'source-over';
      ctx.globalAlpha = 1;
      ctx.clearRect(0, 0, m.cw, m.ch);
      ctx.setTransform(m.ratio, 0, 0, m.ratio, (m.originX - m.left) * m.ratio, (m.originY - m.upper) * m.ratio);
      FujuDomWeb.pathTransform(ctx, m);
      FujuDomWeb.paintShape(ctx, new Path2D(m.d), m, '#000');
      FujuDomWeb.paintMask(ctx, m, source);
    },

    paintShape(ctx, path, m, color) {
      if (m.isStroke) {
        ctx.strokeStyle = color;
        ctx.lineWidth = m.strokeWidth;
        ctx.lineJoin = m.strokeJoin;
        ctx.lineCap = m.strokeCap;
        ctx.miterLimit = m.miterLimit;
        ctx.setLineDash(m.dash || []);
        ctx.lineDashOffset = m.dashOffset;
        if (m.strokeWidth > 0) ctx.stroke(path);
      } else {
        ctx.fillStyle = color;
        ctx.fill(path, m.fillRule);
      }
    },

    // Paint over the alpha of a path or glyphs. The current transform maps the brush's coordinates into the mask.
    paintMask(ctx, m, source) {
      ctx.globalCompositeOperation = 'source-in';
      ctx.globalAlpha = m.opacity;
      if (m.matrix) ctx.transform(...m.matrix);
      // The canvas's box in the paint's own space.
      const t = ctx.getTransform();
      const det = t.a * t.d - t.b * t.c;
      let u0 = Infinity, v0 = Infinity, u1 = -Infinity, v1 = -Infinity;
      for (const [x, y] of [[0, 0], [m.cw, 0], [0, m.ch], [m.cw, m.ch]]) {
        const u = (t.d * (x - t.e) - t.c * (y - t.f)) / det, v = (t.a * (y - t.f) - t.b * (x - t.e)) / det;
        u0 = Math.min(u0, u); u1 = Math.max(u1, u);
        v0 = Math.min(v0, v); v1 = Math.max(v1, v);
      }
      const flat = !Number.isFinite(u0 + u1 + v0 + v1);
      if (!flat && m.stops) {
        if (m.kind >= 1 && m.kind <= 3) {
          const paint = m.line ? ctx.createLinearGradient(...m.line) :
            ctx.createRadialGradient(...(m.focus || [0, 0, 0]), 0, 0, 1);
          for (const s of m.stops) paint.addColorStop(Math.max(0, Math.min(1, s[0])), FujuDomWeb.rgbaCss(s[1], s[2], s[3], s[4]));
          ctx.fillStyle = paint;
        } else {
          ctx.fillStyle = FujuDomWeb.sweepPaint(ctx, m);
        }
        ctx.fillRect(u0, v0, u1 - u0, v1 - v0);
      } else if (!flat && source && source.__fujuUploads) {
        FujuDomWeb.paintPicture(ctx, m, source, u0, v0, u1, v1);
      } else {
        // A map that flattens the paint, or a picture without pixels, paints nothing.
        ctx.setTransform(1, 0, 0, 1, 0, 0);
        ctx.clearRect(0, 0, m.cw, m.ch);
      }
      ctx.globalCompositeOperation = 'source-over';
      ctx.globalAlpha = 1;
    },

    // Angles are clockwise from +x, from 0 up to 360 degrees, as a conic gradient's are from its start at 0; the first
    // and last stops' colours lie outside the sweep.
    sweepPaint(ctx, m) {
      const stops = m.stops, sweep = m.endAngle - m.startAngle;
      const css = (c) => 'rgba(' + Math.round(c[0]) + ',' + Math.round(c[1]) + ',' + Math.round(c[2]) + ',' + (c[3] / 255).toFixed(4) + ')';
      const colorAt = (angle) => {
        const at = (angle - m.startAngle) / sweep;
        let i = 0;
        while (i < stops.length && stops[i][0] <= at) i++;
        if (i === 0) return stops[0].slice(1);
        if (i === stops.length) return stops[i - 1].slice(1);
        const a = stops[i - 1], b = stops[i], k = (at - a[0]) / (b[0] - a[0]);
        return [1, 2, 3, 4].map((c) => a[c] + (b[c] - a[c]) * k);
      };
      const paint = ctx.createConicGradient(0, 0, 0);
      paint.addColorStop(0, css(colorAt(0)));
      const ordered = sweep < 0 ? stops.slice().reverse() : stops;
      for (const s of ordered) {
        const angle = m.startAngle + s[0] * sweep;
        if (angle > 0 && angle < 360) paint.addColorStop(angle / 360, css(s.slice(1)));
      }
      paint.addColorStop(1, css(colorAt(360)));
      return paint;
    },

    // The picture over the area (u0, v0, u1, v1) of its own pixels, wrapped beyond its edges, drawn through the context's
    // map at once: a canvas pattern only repeats, and WebKit's is smoothed whatever the context says and shows its seams.
    paintPicture(ctx, m, source, u0, v0, u1, v1) {
      const left = Math.floor(u0) - 1, right = Math.ceil(u1) + 1, upper = Math.floor(v0) - 1, lower = Math.ceil(v1) + 1;
      const w = Math.max(1, Math.round(m.sw)), h = Math.max(1, Math.round(m.sh));
      const row = FujuDomWeb.wrapPicture(source, m.sx, m.sy, w, h, m.wrapX, left, right, true);
      const area = row && FujuDomWeb.wrapPicture(row, 0, 0, row.width, h, m.wrapY, upper, lower, false);
      if (!area) return;
      ctx.imageSmoothingEnabled = !m.nearest;
      ctx.drawImage(area, left, upper, right - left, lower - upper);
    },

    // A canvas of the pixels `from` to `to` along one axis of a w by h picture in `source`, the pixels beyond its edges
    // being its edge's (0, clamp), those of a copy (1, repeat) or of a copy turned round every other time (2, mirror).
    wrapPicture(source, sx, sy, w, h, wrap, from, to, across) {
      const size = across ? w : h, length = to - from;
      const canvas = document.createElement('canvas');
      const pixels = Math.min(8192, length);
      canvas.width = across ? pixels : w;
      canvas.height = across ? h : pixels;
      const ctx = canvas.getContext('2d');
      if (!ctx) return null;
      ctx.imageSmoothingEnabled = pixels < length;
      const draw = (at, extent, start, count, flip) => {
        const k = (flip ? -1 : 1) * pixels / length, origin = ((flip ? at + extent : at) - from) * pixels / length;
        ctx.setTransform(across ? k : 1, 0, 0, across ? 1 : k, across ? origin : 0, across ? 0 : origin);
        if (across) ctx.drawImage(source, sx + start, sy, count, h, 0, 0, extent, h);
        else ctx.drawImage(source, sx, sy + start, w, count, 0, 0, w, extent);
      };
      if (wrap === 0) {
        if (from < 0) draw(from, -from, 0, 1, false);
        draw(0, size, 0, size, false);
        if (to > size) draw(size, to - size, size - 1, 1, false);
      } else if (length / size > pixels) {
        draw(from, length, 0, size, false); // Copies smaller than a pixel: their mix.
      } else {
        for (let i = Math.floor(from / size); i * size < to; i++) draw(i * size, size, 0, size, wrap === 2 && i % 2 !== 0);
      }
      return canvas;
    },

    drawImageElement(el) {
      const srcCanvas = el.__fujuSource;
      const m = el.__fujuImage;
      el.__fujuDrawn = srcCanvas.__fujuUploads;
      if (el.width !== m.cw) el.width = m.cw;
      if (el.height !== m.ch) el.height = m.ch;
      const ctx = el.getContext('2d');
      if (!ctx) return;
      ctx.globalCompositeOperation = 'source-over';
      ctx.clearRect(0, 0, m.cw, m.ch);
      ctx.imageSmoothingEnabled = !m.nearest;
      ctx.drawImage(srcCanvas, m.sx, m.sy, m.sw, m.sh, 0, 0, m.cw, m.ch);
      if (m.tR !== 255 || m.tG !== 255 || m.tB !== 255) {
        ctx.globalCompositeOperation = 'multiply';
        ctx.fillStyle = 'rgb(' + m.tR + ',' + m.tG + ',' + m.tB + ')';
        ctx.fillRect(0, 0, m.cw, m.ch);
        ctx.globalCompositeOperation = 'destination-in';
        ctx.drawImage(srcCanvas, m.sx, m.sy, m.sw, m.sh, 0, 0, m.cw, m.ch);
        ctx.globalCompositeOperation = 'source-over';
      }
    },

    // The element of a node the page holds, where a kept node's child already is.
    knownNode(w, id) {
      const el = w.nodes.get(id);
      if (!el || !el.__fujuPainted) throw new Error('Node ' + id + ' inside a kept node is unknown');
      return el;
    },

    // ---- What the application asks of the page: each adapter (the WebAssembly module's imports, the socket) calls
    // these. ----

    // Starts listening to the page and returns its flags (PageFlags in Interop/Browser.cs).
    start() {
      document.addEventListener('copy', (e) => FujuDomWeb.onCopy(e));
      document.addEventListener('cut', (e) => FujuDomWeb.onCopy(e));
      document.addEventListener('selectionchange', () => {
        const active = document.activeElement;
        if (!active || !FujuDomWeb.isNativeFieldTarget(active)) return;
        const f = FujuDomWeb.fields.get(active.__fujuFieldId);
        if (f) FujuDomWeb.reportFieldSelection(f);
      });
      let resizePending = false;
      window.addEventListener('resize', () => {
        if (resizePending) return;
        resizePending = true;
        requestAnimationFrame(() => {
          resizePending = false;
          for (const w of FujuDomWeb.windows.values()) FujuDomWeb.onResize(w, null);
          FujuDomWeb.pushAllInsets();
        });
      });
      window.addEventListener('orientationchange', () => requestAnimationFrame(() => FujuDomWeb.pushAllInsets()));
      if (window.visualViewport) {
        window.visualViewport.addEventListener('resize', () => FujuDomWeb.pushAllInsets());
        window.visualViewport.addEventListener('scroll', () => FujuDomWeb.pushAllInsets());
      }
      window.addEventListener('keydown', (e) => {
        FujuDomWeb.forgetPaste();
        const key = (e.key || '').toLowerCase();
        FujuDomWeb.pasteKey = ((e.ctrlKey || e.metaKey) && (e.code === 'KeyV' || key === 'v')) || (e.shiftKey && key === 'insert');
      }, true);
      // Firefox sends the paste to where the page's selection is, which with no text field focused is not the focused
      // element: a read that waits for the event takes it from wherever it comes.
      window.addEventListener('paste', (e) => {
        if (FujuDomWeb.pendingReads) FujuDomWeb.onPaste(null, e);
      });
      window.addEventListener('pointerdown', (e) => {
        FujuDomWeb.forgetPaste();
        FujuDomWeb.pasteKey = false;
        FujuDomWeb.handleGlobalPointerDown(e);
      }, true);
      for (const name of ['fullscreenchange', 'webkitfullscreenchange', 'fullscreenerror', 'webkitfullscreenerror']) {
        document.addEventListener(name, () => FujuDomWeb.onFullScreenChange());
      }
      window.addEventListener('blur', () => { for (const w of FujuDomWeb.windows.values()) FujuDomWeb.setFocus(w, false); });
      window.addEventListener('focus', () => {
        const active = document.activeElement;
        const nothing = !active || active === document.body || active === document.documentElement;
        for (const w of FujuDomWeb.windows.values()) {
          if (w.closed || w.isPopup) continue;
          if (FujuDomWeb.windowOwnsFocus(w)) {
            FujuDomWeb.setFocus(w, true);
          } else if (w.deactivated && nothing) {
            // The page has the focus again and no element of it does (the browser gave it to none): the window that had
            // it takes it. Fuju gives a focused native field the page's focus again as it hears of the activation; any
            // other focused element's mirror takes it here.
            FujuDomWeb.setFocus(w, true);
            const now = document.activeElement;
            if (!now || now === document.body || now === document.documentElement) FujuDomWeb.focusInput(w);
          }
        }
      });
      FujuDomWeb.onCopy = (e) => {
        if (FujuDomWeb.pendingCopy === null) return;
        e.clipboardData.setData('text/plain', FujuDomWeb.pendingCopy);
        if (FujuDomWeb.pendingCopyHtml !== null) e.clipboardData.setData('text/html', FujuDomWeb.pendingCopyHtml);
        e.preventDefault();
      };
      let flags = 0;
      if (globalThis.isSecureContext) flags |= 1;
      if (FujuDomWeb.isApple()) flags |= 2;
      // A page under test can ask the sinks to check what they keep, or to send everything, and to log each frame.
      const debug = globalThis.FujuDomWebDebug;
      if (debug && debug.contentHint === 'verify') flags |= 4;
      if (debug && debug.contentHint === 'ignore') flags |= 8;
      if (debug && debug.frameLog) FujuDomWeb.frameLog = debug.frameLog;
      if (debug && debug.exposeApi) debug.api = FujuDomWeb;
      return flags;
    },

    // Creates window `id` (flags: 1 the main window, 2 shown without the focus) and returns its size in CSS pixels, its
    // size in device pixels, the device pixel ratio and whether it has the focus.
    createWindow(id, title, width, height, flags) {
      const main = (flags & 1) !== 0;
      const element = document.createElement('div');
      element.className = main ? 'fuju-window fuju-main-window' : 'fuju-window fuju-secondary-window';
      element.setAttribute('data-fuju-window-id', String(id));
      if (main) {
        element.style.cssText = 'position:absolute;inset:0;overflow:hidden;overflow:clip;';
        const host = FujuDomWeb.hostElement();
        if (getComputedStyle(host).position === 'static') host.style.position = 'relative';
        host.appendChild(element);
        document.title = title;
      } else {
        element.style.cssText = 'position:fixed;left:50%;top:50%;transform:translate(-50%,-50%);overflow:hidden;overflow:clip;' +
          'width:' + width + 'px;height:' + height + 'px;max-width:100vw;max-height:100vh;' +
          'box-shadow:0 8px 32px rgba(0,0,0,.35);z-index:' + (1000 + id) + ';';
        element.setAttribute('aria-label', title);
        FujuDomWeb.layer().appendChild(element);
      }
      const w = {
        id, element, surface: null, closed: false, isPopup: false, main, cursor: 0, frameRequested: false, frameHandle: 0, delayTimer: 0, metrics: null,
        focused: false, composing: false, discardComposition: false, compositionJustEnded: false,
        lastComposition: null, lastSelection: 0, lastSelectionLength: 0, lastDeleteKeyAt: 0,
        textInput: { active: false, purpose: 0 }, lastInsets: null, deactivated: false,
        a11yRoot: null, a11yNodes: new Map(), a11yFocused: null, a11yFocusedField: null, a11yWindow: null, a11yNextFocused: null,
        a11yNextFocusedField: null, a11yStale: [], a11ySeenFields: new Set(), a11yAnnounced: null, a11yLive: null,
      };
      FujuDomWeb.windows.set(id, w);
      w.input = FujuDomWeb.createInput(w, 'textarea');
      w.password = FujuDomWeb.createInput(w, 'input');
      FujuDomWeb.createSurface(w);
      const m = FujuDomWeb.measure(w, null);
      w.metrics = m;
      FujuDomWeb.watchScale(w);
      if ((flags & 2) === 0) FujuDomWeb.focusInput(w);
      w.focused = document.hasFocus() && FujuDomWeb.windowOwnsFocus(w);
      queueMicrotask(() => FujuDomWeb.pushInsetsForWindow(w));
      return [m.cssWidth, m.cssHeight, m.pxWidth, m.pxHeight, m.dpr, w.focused ? 1 : 0];
    },

    destroyWindow(id) {
      const w = FujuDomWeb.windows.get(id);
      if (!w) return;
      w.closed = true;
      if (w.delayTimer) { clearTimeout(w.delayTimer); w.delayTimer = 0; }
      if (w.frameHandle) cancelAnimationFrame(w.frameHandle);
      w.observer.disconnect();
      if (w.scaleQuery) w.scaleQuery.removeEventListener('change', w.onScale);
      if (w.a11yRoot) { w.a11yRoot.remove(); w.a11yRoot = null; }
      if (w.bitmaps) w.bitmaps.clear();
      if (w.glyphImages) w.glyphImages.clear();
      w.element.remove();
      FujuDomWeb.windows.delete(id);
    },

    // ---- Popups ----
    //
    // A popup (a menu, a tooltip, a flyout, a combo box's list) is a surface of its own, fixed in the page's viewport
    // above the windows, and a window of `windows` as well, where frames, bitmaps, input and frame requests find it. The
    // WebAssembly module creates them through its imports, a page a desktop application serves from its messages.

    // Surface `id`'s place in the page's viewport and the viewport's size: [left, top, width, height, viewport width,
    // viewport height].
    viewportRect(id) {
      const w = FujuDomWeb.windows.get(id);
      const vv = window.visualViewport;
      const vw = vv ? vv.width : window.innerWidth;
      const vh = vv ? vv.height : window.innerHeight;
      if (!w || !w.surface) return [0, 0, 0, 0, vw, vh];
      const r = w.surface.getBoundingClientRect();
      return [r.left, r.top, r.width, r.height, vw, vh];
    },

    // Creates popup `id` of window or popup `ownerId`, hidden until its first frame (showPopup), and returns its size in
    // CSS pixels, in device pixels and the device pixel ratio.
    createPopup(id, ownerId, left, top, width, height, zIndex, opaque) {
      const element = document.createElement('div');
      element.className = 'fuju-popup';
      element.setAttribute('data-fuju-popup-id', String(id));
      element.style.cssText = 'position:fixed;left:' + left + 'px;top:' + top + 'px;width:' + width + 'px;height:' + height + 'px;' +
        'overflow:hidden;overflow:clip;visibility:hidden;z-index:' + (2000 + zIndex) + ';background:' + (opaque ? '#fff' : 'transparent') + ';';
      FujuDomWeb.layer().appendChild(element);
      const w = {
        id, ownerId, element, surface: null, closed: false, isPopup: true, cursor: 0,
        frameRequested: false, frameHandle: 0, delayTimer: 0, metrics: null,
      };
      FujuDomWeb.windows.set(id, w);
      FujuDomWeb.popups.set(id, w);
      FujuDomWeb.createSurface(w);
      const m = FujuDomWeb.measure(w, null);
      w.metrics = m;
      FujuDomWeb.watchScale(w);
      return [m.cssWidth, m.cssHeight, m.pxWidth, m.pxHeight, m.dpr];
    },

    // Moves and sizes popup `id` and returns its metrics as createPopup does, or null for a popup that is gone.
    movePopup(id, left, top, width, height) {
      const w = FujuDomWeb.popups.get(id);
      if (!w || w.closed) return null;
      w.element.style.left = left + 'px';
      w.element.style.top = top + 'px';
      w.element.style.width = width + 'px';
      w.element.style.height = height + 'px';
      const m = FujuDomWeb.measure(w, null);
      w.metrics = m;
      return [m.cssWidth, m.cssHeight, m.pxWidth, m.pxHeight, m.dpr];
    },

    showPopup(id) {
      const w = FujuDomWeb.popups.get(id);
      if (w && !w.closed) w.element.style.visibility = 'visible';
    },

    destroyPopup(id) {
      const w = FujuDomWeb.popups.get(id) || FujuDomWeb.windows.get(id);
      if (!w) return;
      w.closed = true;
      if (w.delayTimer) { clearTimeout(w.delayTimer); w.delayTimer = 0; }
      if (w.frameHandle) cancelAnimationFrame(w.frameHandle);
      w.observer.disconnect();
      if (w.scaleQuery) w.scaleQuery.removeEventListener('change', w.onScale);
      if (w.bitmaps) w.bitmaps.clear();
      if (w.glyphImages) w.glyphImages.clear();
      w.element.remove();
      FujuDomWeb.popups.delete(id);
      FujuDomWeb.windows.delete(id);
    },

    requestFrame(id) {
      const w = FujuDomWeb.windows.get(id);
      if (!w || w.closed) return;
      if (w.delayTimer) { clearTimeout(w.delayTimer); w.delayTimer = 0; }
      if (w.frameRequested) return;
      w.frameRequested = true;
      w.frameHandle = requestAnimationFrame((time) => FujuDomWeb.runFrame(w, time));
    },

    requestFrameAfter(id, delayMs) {
      const w = FujuDomWeb.windows.get(id);
      if (!w || w.closed) return;
      if (w.delayTimer) { clearTimeout(w.delayTimer); w.delayTimer = 0; }
      w.delayTimer = setTimeout(() => {
        w.delayTimer = 0;
        if (!w.closed && !w.frameRequested) {
          w.frameRequested = true;
          w.frameHandle = requestAnimationFrame((time) => FujuDomWeb.runFrame(w, time));
        }
      }, Math.max(0, delayMs));
    },

    setTitle(id, text) {
      const w = FujuDomWeb.windows.get(id);
      if (!w) return;
      if (w.element.classList.contains('fuju-main-window')) document.title = text;
      else w.element.setAttribute('aria-label', text);
    },

    setCursor(id, shape) {
      const w = FujuDomWeb.windows.get(id);
      if (!w || !w.surface) return;
      w.cursor = shape >= 0 && shape < FujuDomWeb.CURSORS.length ? shape : 0;
      w.surface.style.cursor = FujuDomWeb.CURSORS[w.cursor];
    },

    setTextInput(id, active, purpose, x, y, width, height) {
      const w = FujuDomWeb.windows.get(id);
      if (!w) return;
      const was = w.textInput;
      const target = active && purpose === 2 ? w.password : w.input;
      for (const input of [w.input, w.password]) {
        input.style.left = x + 'px';
        input.style.top = y + 'px';
        input.style.width = Math.max(1, width) + 'px';
        input.style.height = Math.max(1, height) + 'px';
      }
      if (was.active === !!active && was.purpose === purpose) return;
      if (w.composing) {
        w.discardComposition = true;
        const hadFocus = document.activeElement === w.input || document.activeElement === w.password;
        w.input.blur();
        w.password.blur();
        w.composing = false;
        if (hadFocus) FujuDomWeb.focusHiddenInput(w, target);
        w.discardComposition = false;
      }
      w.textInput = { active: !!active, purpose };
      for (const input of [w.input, w.password]) {
        input.value = '';
        input.readOnly = !active;
        input.setAttribute('inputmode', active ? FujuDomWeb.INPUT_MODES[purpose] || 'text' : 'none');
        if (active && purpose === 7) input.setAttribute('enterkeyhint', 'search');
        else input.removeAttribute('enterkeyhint');
      }
      // Text input moves the focus between the hidden input and the mirror while the window has it.
      const focused = document.activeElement;
      const hidden = focused === w.input || focused === w.password;
      if (!hidden && !(w.a11yRoot && w.a11yRoot.contains(focused))) return;
      if (hidden && was.active && !active) focused.blur();
      FujuDomWeb.focusInput(w);
    },

    // Gives bitmap `bitmapId` of a surface new pixels: `pixels` (a Uint8Array) holds width * height premultiplied RGBA
    // pixels.
    uploadBitmap(surfaceId, bitmapId, width, height, pixels) {
      const w = FujuDomWeb.windows.get(surfaceId) || FujuDomWeb.popups.get(surfaceId);
      if (!w || w.closed || width <= 0 || height <= 0 || pixels.length < width * height * 4) return;
      const canvas = FujuDomWeb.bitmapCanvas(w, bitmapId);
      if (canvas.width !== width) canvas.width = width;
      if (canvas.height !== height) canvas.height = height;
      const ctx = canvas.getContext('2d');
      if (!ctx) return;
      const total = width * height * 4;
      const out = new Uint8ClampedArray(total);
      const src = pixels;
      for (let i = 0; i < total; i += 4) {
        const a = src[i + 3];
        if (a === 255 || a === 0) {
          out[i] = src[i];
          out[i + 1] = src[i + 1];
          out[i + 2] = src[i + 2];
          out[i + 3] = a;
        } else {
          const half = a >> 1;
          out[i] = Math.min(255, ((src[i] * 255 + half) / a) | 0);
          out[i + 1] = Math.min(255, ((src[i + 1] * 255 + half) / a) | 0);
          out[i + 2] = Math.min(255, ((src[i + 2] * 255 + half) / a) | 0);
          out[i + 3] = a;
        }
      }
      ctx.putImageData(new ImageData(out, width, height), 0, 0);
      canvas.__fujuUploads = (canvas.__fujuUploads || 0) + 1;
      // New pixels for a bitmap already shown: every element showing it is drawn again, whether or not a node draws it
      // in the frame that follows.
      if (canvas.__fujuUsers) {
        for (const el of canvas.__fujuUsers) {
          if (!el.isConnected || el.__fujuSource !== canvas) canvas.__fujuUsers.delete(el);
          else if (el.__fujuDrawn === canvas.__fujuUploads) continue;
          else if (el.__fujuKind === 'path-canvas') FujuDomWeb.drawPathCanvas(el);
          else FujuDomWeb.drawImageElement(el);
        }
        if (w.composites) FujuDomWeb.composeLayers(w);
      }
    },

    // Registers a face with the page as a FontFace of `family`; `source` is its bytes or its URL. The promise gives 0
    // once the page has the face, -1 when it cannot.
    registerFont(family, source, isVariable, minWeight, maxWeight, weight, italic, deferred = false) {
      const descriptors = {
        weight: isVariable ? (Math.round(minWeight) + ' ' + Math.round(maxWeight)) : String(weight),
        style: italic ? 'italic' : 'normal',
      };
      if (typeof FontFace !== 'function' || !document.fonts) return Promise.resolve(-1);
      try {
        const face = new FontFace(family, typeof source === 'string' ? 'url(' + JSON.stringify(source) + ')' : source, descriptors);
        if (deferred) {
          document.fonts.add(face);
          face.loaded.then(() => FujuDomWeb.fontsChanged(), () => console.warn('Fuju: could not load ' + family));
          return Promise.resolve(0);
        }
        return face.load().then(
          (loaded) => {
            document.fonts.add(loaded);
            FujuDomWeb.fontsChanged();
            return 0;
          },
          () => -1);
      } catch (_) {
        return Promise.resolve(-1);
      }
    },
  },
});
