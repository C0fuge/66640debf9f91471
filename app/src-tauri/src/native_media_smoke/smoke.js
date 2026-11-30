/* No network, Blob URLs, filesystem paths or replacement protocol handlers. */
(async () => {
  const invoke = window.__TAURI_INTERNALS__.invoke;
  let stage = 'boot', kind = 'none', mediaError = 0, coreError = 'none';
  const diagnostic = (failure = 'none', exception = 'none') => ({ stage, kind, failure, exception, mediaError, coreError });
  const fault = (failure, cause) => Object.assign(new Error('Native smoke assertion failed'), {
    smokeFailure: failure, nativeException: cause?.name ?? 'none',
  });
  const check = (condition) => { if (!condition) throw fault('assertion'); };
  const at = async (next) => {
    stage = next;
    await invoke('smoke_trace', { diagnostic: diagnostic() });
  };
  const request = async (method, params) => {
    let reply;
    try { reply = await invoke('core_request', { request: { method, params } }); }
    catch (error) { throw fault('ipc', error); }
    if (reply?.ok !== true) {
      coreError = ['invalid_request', 'not_found', 'unsupported', 'conflict', 'unavailable', 'internal'].includes(reply?.error?.code) ? reply.error.code : 'other';
      throw fault('core_refusal');
    }
    return reply.value;
  };
  const event = (element, name, act) => new Promise((resolve, reject) => {
    const timer = setTimeout(() => finish(fault('event_timeout')), 20000);
    const success = () => finish();
    const errorListener = () => {
      const code = element.error?.code;
      mediaError = Number.isInteger(code) && code >= 1 && code <= 4 ? code : 0;
      finish(fault('media_error'));
    };
    const finish = (error) => {
      clearTimeout(timer); element.removeEventListener(name, success); element.removeEventListener('error', errorListener);
      error ? reject(error) : resolve();
    };
    element.addEventListener(name, success, { once: true }); element.addEventListener('error', errorListener, { once: true });
    try {
      const pending = act();
      // Keep the actual rejected play() exception category. No synthetic error
      // event substitutes for native playing/metadata/seek completion.
      if (pending?.catch) pending.catch((error) => finish(fault('javascript', error)));
    } catch (error) { finish(fault('javascript', error)); }
  });
  const mustRefuse = (element, successName, url) => new Promise((resolve, reject) => {
    const timer = setTimeout(() => finish(fault('denial_timeout')), 10000);
    const success = () => finish(fault('unexpected_decode'));
    const error = () => finish();
    const finish = (failure) => {
      clearTimeout(timer); element.removeEventListener(successName, success); element.removeEventListener('error', error);
      failure ? reject(failure) : resolve();
    };
    element.addEventListener(successName, success, { once: true }); element.addEventListener('error', error, { once: true });
    element.src = url;
  });
  let active = null;
  try {
    await at('location');
    check(location.protocol === 'tauri:' && location.hostname === 'localhost' && !location.port && !location.search && !location.hash);
    // Open sequentially through the actual production JSON command; never
    // pre-open three sessions and bypass the product's two-session limit.
    for (let i = 0; i < selections.length; i++) {
      kind = ['image', 'audio', 'video'][i]; mediaError = 0; coreError = 'none';
      await at('open');
      const descriptor = await request('openCachedMedia', selections[i]); active = descriptor.sessionId;
      await at('descriptor');
      check(/^[a-f0-9]{32}$/.test(active));
      check(descriptor.kind === kind);
      const url = `ch-media://localhost/${active}`;
      if (i === 0) {
        const image = document.createElement('img'); document.body.append(image);
        await at('image_decode');
        await event(image, 'load', () => { image.src = url; });
        await at('image_dimensions'); check(image.naturalWidth > 0 && image.naturalHeight > 0);
        image.removeAttribute('src'); image.remove();
        // Exercise the production current-URL check with a real permitted
        // same-document fragment change; main label and live token stay equal.
        // Custom schemes cannot rewrite their pathname through replaceState.
        const original = location.href;
        await at('untrusted_location'); history.replaceState(null, '', original + '#not-main');
        const refused = document.createElement('img'); document.body.append(refused);
        try {
          await at('untrusted_decode');
          await mustRefuse(refused, 'load', url);
        } finally {
          // Do not replace the failed assertion's stage with cleanup progress.
          refused.removeAttribute('src'); refused.remove(); history.replaceState(null, '', original);
        }
        await at('restore_location');
      } else {
        const media = document.createElement(i === 1 ? 'audio' : 'video');
        media.controls = true; media.muted = true; media.preload = 'metadata'; document.body.append(media);
        await at('metadata');
        await event(media, 'loadedmetadata', () => { media.src = url; media.load(); });
        await at('duration'); check(Number.isFinite(media.duration) && media.duration >= 3);
        await at('controls'); check(media.controls);
        await at('playing'); await event(media, 'playing', () => media.play());
        media.pause();
        const target = Math.min(2, media.duration / 2);
        await at('seek'); await event(media, 'seeked', () => { media.currentTime = target; });
        await at('seek_position'); check(Math.abs(media.currentTime - target) < 0.3);
        await at('replay'); await event(media, 'playing', () => media.play());
        media.pause(); media.removeAttribute('src'); media.load(); media.remove();
      }
      await at('close'); check(await request('closeCachedMedia', { sessionId: active }) === null);
      const closed = active; active = null;
      // A genuine expired URL must fail in the same production adapter, rather
      // than become a reusable filesystem capability after explicit Close.
      const stale = document.createElement(i === 0 ? 'img' : i === 1 ? 'audio' : 'video'); document.body.append(stale);
      await at('closed_decode');
      await mustRefuse(stale, i === 0 ? 'load' : 'loadedmetadata', `ch-media://localhost/${closed}`);
      stale.removeAttribute('src'); if (i !== 0) stale.load(); stale.remove();
    }
    await at('complete');
    await invoke('smoke_result', { passed: true, diagnostic: diagnostic() });
  } catch (error) {
    // Preserve the actual failure before best-effort Close can change the
    // status or fail separately. Never report exception messages or params.
    const failed = diagnostic(error?.smokeFailure ?? 'javascript', error?.nativeException ?? error?.name ?? 'other');
    if (active) { try { await request('closeCachedMedia', { sessionId: active }); } catch (_) {} }
    await invoke('smoke_result', { passed: false, diagnostic: failed });
  }
})();
