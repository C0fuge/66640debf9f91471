/* No network, Blob URLs, filesystem paths or replacement protocol handlers. */
(async () => {
  const invoke = window.__TAURI_INTERNALS__.invoke;
  const check = (condition) => { if (!condition) throw new Error('Synthetic media assertion failed'); };
  const request = async (method, params) => {
    const reply = await invoke('core_request', { request: { method, params } });
    check(reply?.ok === true); return reply.value;
  };
  const event = (element, name, act) => new Promise((resolve, reject) => {
    const timer = setTimeout(() => finish(new Error('Media event timeout')), 20000);
    const success = () => finish();
    const error = () => finish(new Error('Actual native media decode failed'));
    const finish = (error) => {
      clearTimeout(timer); element.removeEventListener(name, success); element.removeEventListener('error', errorListener);
      error ? reject(error) : resolve();
    };
    const errorListener = error;
    element.addEventListener(name, success, { once: true }); element.addEventListener('error', errorListener, { once: true });
    try { act(); } catch (error) { finish(error); }
  });
  let active = null;
  try {
    check(location.protocol === 'tauri:' && location.hostname === 'localhost' && !location.port && !location.search && !location.hash);
    // Open sequentially through the actual production JSON command; never
    // pre-open three sessions and bypass the product's two-session limit.
    for (let i = 0; i < selections.length; i++) {
      const descriptor = await request('openCachedMedia', selections[i]); active = descriptor.sessionId;
      check(/^[a-f0-9]{32}$/.test(active));
      check(descriptor.kind === ['image', 'audio', 'video'][i]);
      const url = `ch-media://localhost/${active}`;
      if (i === 0) {
        const image = document.createElement('img'); document.body.append(image);
        await event(image, 'load', () => { image.src = url; }); check(image.naturalWidth > 0 && image.naturalHeight > 0);
        image.removeAttribute('src'); image.remove();
        // Exercise the production current-URL check with a real permitted
        // same-document fragment change; main label and live token stay equal.
        // Custom schemes cannot rewrite their pathname through replaceState.
        const original = location.href;
        history.replaceState(null, '', original + '#not-main');
        const refused = document.createElement('img'); document.body.append(refused);
        try {
          await new Promise((resolve, reject) => {
            const timer = setTimeout(() => reject(new Error('Untrusted current URL did not settle')), 10000);
            refused.onload = () => { clearTimeout(timer); reject(new Error('Untrusted current URL received bytes')); };
            refused.onerror = () => { clearTimeout(timer); resolve(); }; refused.src = url;
          });
        } finally { refused.removeAttribute('src'); refused.remove(); history.replaceState(null, '', original); }

      } else {
        const media = document.createElement(i === 1 ? 'audio' : 'video');
        media.controls = true; media.muted = true; media.preload = 'metadata'; document.body.append(media);
        await event(media, 'loadedmetadata', () => { media.src = url; media.load(); });
        check(Number.isFinite(media.duration) && media.duration >= 3); check(media.controls);
        await event(media, 'playing', () => { void media.play().catch(() => media.dispatchEvent(new Event('error'))); });
        media.pause();
        const target = Math.min(2, media.duration / 2);
        await event(media, 'seeked', () => { media.currentTime = target; });
        check(Math.abs(media.currentTime - target) < 0.3);
        await event(media, 'playing', () => { void media.play().catch(() => media.dispatchEvent(new Event('error'))); });
        media.pause(); media.removeAttribute('src'); media.load(); media.remove();
      }
      check(await request('closeCachedMedia', { sessionId: active }) === null);
      const closed = active; active = null;
      // A genuine expired URL must fail in the same production adapter, rather
      // than become a reusable filesystem capability after explicit Close.
      const stale = document.createElement(i === 0 ? 'img' : i === 1 ? 'audio' : 'video'); document.body.append(stale);
      await new Promise((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error('Revoked URL did not settle')), 10000);
        stale.addEventListener(i === 0 ? 'load' : 'loadedmetadata', () => { clearTimeout(timer); reject(new Error('Revoked session still decoded')); }, { once: true });
        stale.onerror = () => { clearTimeout(timer); resolve(); }; stale.src = `ch-media://localhost/${closed}`;
      });
      stale.removeAttribute('src'); if (i !== 0) stale.load(); stale.remove();
    }
    await invoke('smoke_result', { passed: true });
  } catch (_) {
    if (active) { try { await request('closeCachedMedia', { sessionId: active }); } catch (_) {} }
    await invoke('smoke_result', { passed: false });
  }
})();
