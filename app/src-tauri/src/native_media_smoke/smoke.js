/* Real native image route; raw IPC bytes become bounded audio/video Blobs. */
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
  const binaryArgs = (descriptor) => ({ sessionId: descriptor.sessionId, expectedMime: descriptor.mime, expectedLength: descriptor.byteLength });
  const mustRefuseBinary = async (args) => {
    let refused = false;
    try { await invoke('cached_media_bytes', args); } catch (_) { refused = true; }
    check(refused);
  };
  let active = null, activeMedia = null, activeBlob = null;
  const disposeMedia = () => {
    // Stop/release the actual decoder before revoking its delivered bytes.
    try {
      if (activeMedia) {
        activeMedia.pause(); activeMedia.removeAttribute('src'); activeMedia.load(); activeMedia.remove(); activeMedia = null;
      }
    } finally {
      if (activeBlob) { URL.revokeObjectURL(activeBlob); activeBlob = null; }
    }
  };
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
        const original = location.href;
        await at('untrusted_binary'); history.replaceState(null, '', original + '#not-main');
        try { await mustRefuseBinary(binaryArgs(descriptor)); }
        finally { history.replaceState(null, '', original); }
        await at('bad_binary_expectations');
        await mustRefuseBinary({ ...binaryArgs(descriptor), expectedLength: '01' });
        await mustRefuseBinary({ ...binaryArgs(descriptor), expectedLength: '1' });
        await mustRefuseBinary({ ...binaryArgs(descriptor), expectedMime: i === 1 ? 'video/webm' : 'audio/wav' });
        await at('range_probe');
        // A real fixed-range App worker + exact synthetic-byte assertion, not
        // a claim that GStreamer's URI source understands the custom scheme.
        check(await invoke('smoke_media_probe', { sessionId: active, assetIndex: i, closed: false }) === null);
        await at('binary');
        const bytes = await invoke('cached_media_bytes', binaryArgs(descriptor));
        await at('binary_length');
        check(bytes instanceof ArrayBuffer);
        check(/^[1-9][0-9]*$/.test(descriptor.byteLength));
        check(BigInt(bytes.byteLength) === BigInt(descriptor.byteLength) && bytes.byteLength <= 64 * 1024 * 1024);
        check(descriptor.mime === (i === 1 ? 'audio/wav' : 'video/webm'));
        await at('blob_create');
        // Explicit full-buffer/Blob/decoder copies are finite per-file memory,
        // not streaming playback or a global process-RSS bound.
        activeBlob = URL.createObjectURL(new Blob([bytes], { type: descriptor.mime }));
        const media = document.createElement(i === 1 ? 'audio' : 'video');
        activeMedia = media;
        media.controls = true; media.muted = true; media.preload = 'metadata'; document.body.append(media);
        await at('metadata');
        await event(media, 'loadedmetadata', () => { media.src = activeBlob; media.load(); });
        await at('duration'); check(Number.isFinite(media.duration) && media.duration >= 3);
        await at('controls'); check(media.controls && !media.autoplay);
        await at('playing'); await event(media, 'playing', () => media.play());
        media.pause();
        const target = Math.min(2, media.duration / 2);
        await at('seek'); await event(media, 'seeked', () => { media.currentTime = target; });
        await at('seek_position'); check(Math.abs(media.currentTime - target) < 0.3);
        await at('replay'); await event(media, 'playing', () => media.play());
        const revoked = activeBlob;
        await at('blob_dispose'); disposeMedia();
        const staleBlob = document.createElement(i === 1 ? 'audio' : 'video'); document.body.append(staleBlob);
        await at('revoked_blob');
        await mustRefuse(staleBlob, 'loadedmetadata', revoked);
        staleBlob.removeAttribute('src'); staleBlob.load(); staleBlob.remove();
      }
      await at('close'); check(await request('closeCachedMedia', { sessionId: active }) === null);
      const closed = active; active = null;
      await at('closed_native');
      check(await invoke('smoke_media_probe', { sessionId: closed, assetIndex: i, closed: true }) === null);
      if (i === 0) {
        // Preserve the real closed-token image route404/decode refusal too.
        const stale = document.createElement('img'); document.body.append(stale);
        await at('closed_decode');
        await mustRefuse(stale, 'load', `ch-media://localhost/${closed}`);
        stale.removeAttribute('src'); stale.remove();
      } else {
        await mustRefuseBinary({ sessionId: closed, expectedMime: descriptor.mime, expectedLength: descriptor.byteLength });
      }
    }
    kind = 'image'; mediaError = 0; coreError = 'none';
    await at('thumbnail_list');
    const choices = await request('listStickerChoices', { accountId: thumbnailRecipe.accountId, source: 'recent' });
    check(Object.keys(choices).length === 8 && choices.sendContext === null && choices.actionContext === null && typeof choices.previewContext === 'string'
      && (choices.choicePackContext === null || typeof choices.choicePackContext === 'string'));
    check(choices.items.length === 1 && Object.keys(choices.items[0]).length === 5 && choices.items[0].format === 'animated');
    await at('thumbnail_open');
    const thumbnail = await request('openStickerThumbnail', { accountId: thumbnailRecipe.accountId,
      stickerId: choices.items[0].stickerId, previewContext: choices.previewContext });
    check(Object.keys(thumbnail).length === 4 && thumbnail.kind === 'image' && thumbnail.mime === 'image/png');
    check(/^[a-f0-9]{32}$/.test(thumbnail.sessionId) && /^[1-9][0-9]*$/.test(thumbnail.byteLength) && BigInt(thumbnail.byteLength) <= 2097152n);
    active = thumbnail.sessionId;
    const thumbnailImage = document.createElement('img'); document.body.append(thumbnailImage);
    try {
      await at('thumbnail_decode');
      await event(thumbnailImage, 'load', () => { thumbnailImage.src = `ch-media://localhost/${active}`; });
      check(thumbnailImage.naturalWidth > 0 && thumbnailImage.naturalHeight > 0);
      check(await invoke('smoke_media_probe', { sessionId: active, assetIndex: 3, closed: false }) === null);
      await mustRefuseBinary(binaryArgs(thumbnail));
    } finally { thumbnailImage.removeAttribute('src'); thumbnailImage.remove(); }
    await at('thumbnail_close'); check(await request('closeCachedMedia', { sessionId: active }) === null);
    const closedThumbnail = active; active = null;
    await at('thumbnail_closed');
    check(await invoke('smoke_media_probe', { sessionId: closedThumbnail, assetIndex: 3, closed: true }) === null);
    const staleThumbnail = document.createElement('img'); document.body.append(staleThumbnail);
    try { await mustRefuse(staleThumbnail, 'load', `ch-media://localhost/${closedThumbnail}`); }
    finally { staleThumbnail.removeAttribute('src'); staleThumbnail.remove(); }
    await at('complete');
    await invoke('smoke_result', { passed: true, diagnostic: diagnostic() });
  } catch (error) {
    // Preserve the actual failure before best-effort Close can change the
    // status or fail separately. Never report exception messages or params.
    const failed = diagnostic(error?.smokeFailure ?? 'javascript', error?.nativeException ?? error?.name ?? 'other');
    disposeMedia();
    if (active) { try { await request('closeCachedMedia', { sessionId: active }); } catch (_) {} }
    await invoke('smoke_result', { passed: false, diagnostic: failed });
  }
})();
