/* Real native image route; raw IPC bytes become bounded audio/video Blobs. */
(async () => {
  const invoke = window.__TAURI_INTERNALS__.invoke;
  let stage = 'boot', kind = 'none', mediaError = 0, coreError = 'none';
  let loopEvents = null;
  const milliseconds = value => Number.isFinite(value) && value >= 0 && value <= 60 ? Math.round(value * 1000) : -1;
  const diagnostic = (failure = 'none', exception = 'none') => ({
    stage, kind, failure, exception, mediaError, coreError,
    media: activeMedia ? {
      timeMs: milliseconds(activeMedia.currentTime), durationMs: milliseconds(activeMedia.duration),
      paused: activeMedia.paused, ended: activeMedia.ended, seeking: activeMedia.seeking,
      readyState: activeMedia.readyState, networkState: activeMedia.networkState,
    } : null,
    loopEvents: loopEvents ? {...loopEvents} : null,
  });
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
    let observed = false, completed = false, settled = false;
    const timer = setTimeout(() => finish(fault('event_timeout')), 20000);
    const success = () => { observed = true; if (completed) finish(); };
    const errorListener = () => {
      const code = element.error?.code;
      mediaError = Number.isInteger(code) && code >= 1 && code <= 4 ? code : 0;
      finish(fault('media_error'));
    };
    const finish = (error) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer); element.removeEventListener(name, success); element.removeEventListener('error', errorListener);
      error ? reject(error) : resolve();
    };
    element.addEventListener(name, success, { once: true }); element.addEventListener('error', errorListener, { once: true });
    try {
      const pending = act();
      // The playing event can precede settlement of play(). Await both before
      // a caller pauses/seeks; a later rejection must not be silently ignored
      // because the event already resolved this assertion.
      Promise.resolve(pending).then(() => {
        completed = true; if (observed) finish();
      }, error => finish(fault('javascript', error)));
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
        await at('image_copy');
        await invoke('copy_cached_image', { sessionId: active });
        const [width, height] = await invoke('smoke_clipboard_dimensions');
        check(width === image.naturalWidth && height === image.naturalHeight);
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
        await at('closed_copy');
        for (const command of ['copy_cached_image', 'show_cached_media_folder']) {
          let refused = false;
          try { await invoke(command, { sessionId: closed }); } catch (_) { refused = true; }
          check(refused);
        }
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
    check(Object.keys(choices).length === 9 && choices.clipContext === null && choices.sendContext === null && choices.actionContext === null && typeof choices.previewContext === 'string'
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
    kind = 'image'; mediaError = 0; coreError = 'none';
    await at('chat_thumbnail_list');
    const previewAccount = selections[0].thread.accountId;
    const chatRows = await request('listChats', {accountId: previewAccount, archived: null});
    const previewRow = chatRows.find(row => row.thread.chatId === 'chat-list-preview');
    const preview = previewRow?.lastMessageThumbnail;
    check(previewRow?.thread.accountId === previewAccount && previewRow.thread.topicId === null);
    check(preview?.kind === 'photo' && preview.messageId === 'preview-image'
      && /^[a-f0-9]{64}$/.test(preview.revision) && /^[1-9][0-9]*$/.test(preview.rowKey));
    await at('chat_thumbnail_open');
    const wrongRevision = (preview.revision[0] === 'a' ? 'b' : 'a') + preview.revision.slice(1);
    check(await request('openChatThumbnail', {thread: previewRow.thread, thumbnail: {...preview, revision: wrongRevision}}) === null);
    const chatThumbnail = await request('openChatThumbnail', {thread: previewRow.thread, thumbnail: preview});
    check(chatThumbnail?.kind === 'image' && chatThumbnail.mime === 'image/png' && Object.keys(chatThumbnail).length === 4);
    check(/^[a-f0-9]{32}$/.test(chatThumbnail.sessionId) && /^[1-9][0-9]*$/.test(chatThumbnail.byteLength));
    active = chatThumbnail.sessionId;
    const chatImage = document.createElement('img'); document.body.append(chatImage);
    try {
      await at('chat_thumbnail_decode');
      await event(chatImage, 'load', () => { chatImage.src = `ch-media://localhost/${active}`; });
      check(chatImage.naturalWidth > 0 && chatImage.naturalHeight > 0);
      check(await invoke('smoke_media_probe', {sessionId: active, assetIndex: 6, closed: false}) === null);
      await mustRefuseBinary(binaryArgs(chatThumbnail));
    } finally { chatImage.removeAttribute('src'); chatImage.remove(); }
    await at('chat_thumbnail_close');
    check(await request('closeCachedMedia', {sessionId: active}) === null);
    const closedChatThumbnail = active; active = null;
    await at('chat_thumbnail_closed');
    check(await invoke('smoke_media_probe', {sessionId: closedChatThumbnail, assetIndex: 6, closed: true}) === null);
    const staleChatImage = document.createElement('img'); document.body.append(staleChatImage);
    try { await mustRefuse(staleChatImage, 'load', `ch-media://localhost/${closedChatThumbnail}`); }
    finally { staleChatImage.removeAttribute('src'); staleChatImage.remove(); }
    kind = 'image'; mediaError = 0; coreError = 'none';
    await at('profile_read');
    const profileView = await request('getOwnProfile', { accountId: profilePhotoRecipe.accountId });
    check(profileView.profile.userId === profilePhotoRecipe.userId && /^[a-f0-9]{32}$/.test(profileView.photoContext));
    await at('profile_open');
    const profileResult = await request('openProfilePhoto', {accountId: profilePhotoRecipe.accountId, photoContext: profileView.photoContext});
    check(Object.keys(profileResult).length === 3 && profileResult.accountId === profilePhotoRecipe.accountId && profileResult.userId === profilePhotoRecipe.userId);
    const profilePhoto = profileResult.descriptor;
    check(Object.keys(profilePhoto).length === 4 && profilePhoto.kind === 'image' && profilePhoto.mime === 'image/png');
    check(/^[a-f0-9]{32}$/.test(profilePhoto.sessionId) && /^[1-9][0-9]*$/.test(profilePhoto.byteLength) && BigInt(profilePhoto.byteLength) <= 2097152n);
    active = profilePhoto.sessionId;
    const profileImage = document.createElement('img'); document.body.append(profileImage);
    try {
      await at('profile_decode');
      await event(profileImage, 'load', () => { profileImage.src = `ch-media://localhost/${active}`; });
      check(profileImage.naturalWidth > 0 && profileImage.naturalHeight > 0);
      check(await invoke('smoke_media_probe', {sessionId: active, assetIndex: 5, closed: false}) === null);
      await mustRefuseBinary(binaryArgs(profilePhoto));
    } finally { profileImage.removeAttribute('src'); profileImage.remove(); }
    await at('profile_close'); check(await request('closeCachedMedia', {sessionId: active}) === null);
    const closedProfile = active; active = null;
    await at('profile_closed');
    check(await invoke('smoke_media_probe', {sessionId: closedProfile, assetIndex: 5, closed: true}) === null);
    const staleProfile = document.createElement('img'); document.body.append(staleProfile);
    try { await mustRefuse(staleProfile, 'load', `ch-media://localhost/${closedProfile}`); }
    finally { staleProfile.removeAttribute('src'); staleProfile.remove(); }
    kind = 'video'; mediaError = 0; coreError = 'none';
    await at('clip_list');
    const clips = await request('listStickerChoices', { accountId: clipRecipe.accountId, source: 'recent' });
    check(Object.keys(clips).length === 9 && typeof clips.clipContext === 'string');
    check(clips.items.length === 1 && Object.keys(clips.items[0]).length === 5 && clips.items[0].format === 'video');
    await at('clip_open');
    const clip = await request('openStickerClip', {accountId: clipRecipe.accountId, stickerId: clips.items[0].stickerId, clipContext: clips.clipContext});
    check(Object.keys(clip).length === 4 && clip.kind === 'video' && clip.mime === 'video/webm');
    check(/^[a-f0-9]{32}$/.test(clip.sessionId) && /^[1-9][0-9]*$/.test(clip.byteLength));
    active = clip.sessionId;
    await at('clip_binary');
    const clipBytes = await invoke('cached_media_bytes', binaryArgs(clip));
    check(clipBytes instanceof ArrayBuffer && BigInt(clipBytes.byteLength) === BigInt(clip.byteLength) && clipBytes.byteLength <= 8388608);
    check(await invoke('smoke_media_probe', {sessionId: active, assetIndex: 4, closed: false}) === null);
    activeBlob = URL.createObjectURL(new Blob([clipBytes], {type: clip.mime}));
    const video = document.createElement('video'); activeMedia = video;
    video.controls = true; video.muted = true; video.preload = 'metadata'; document.body.append(video);
    await at('clip_metadata');
    await event(video, 'loadeddata', () => {video.src = activeBlob; video.load();});
    check(video.videoWidth === 512 && video.videoHeight === 512 && video.controls && !video.autoplay);
    check(Number.isFinite(video.duration) && video.duration > 1.8 && video.duration <= 3);
    const canvas = document.createElement('canvas'); canvas.width = canvas.height = 512;
    const context = canvas.getContext('2d', {willReadFrequently: true}); check(context !== null);
    const frame = async (position) => {
      await event(video, 'seeked', () => {video.currentTime = position;});
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      context.clearRect(0, 0, 512, 512); context.drawImage(video, 0, 0);
    };
    const pixel = (x, y) => context.getImageData(x, y, 1, 1).data;
    const red = value => value[0] > 150 && value[1] < 80 && value[2] < 80 && value[3] > 240;
    await at('clip_pixels'); await frame(0.1);
    check(pixel(0, 0)[3] <= 4 && red(pixel(112, 256)));
    await at('clip_seek'); await frame(1.1);
    check(pixel(0, 0)[3] <= 4 && pixel(112, 256)[3] <= 4 && red(pixel(272, 256)));
    await at('clip_play'); await event(video, 'playing', () => video.play()); video.pause();
    await at('clip_loop_seek'); video.loop = true;
    // Fixed counters distinguish a stuck seek/play from automatic loop seeks
    // or an ended/stalled decoder. No URLs, bytes or exception text are logged.
    loopEvents = {timeupdate: 0, seeking: 0, seeked: 0, playing: 0, pause: 0, ended: 0, waiting: 0, stalled: 0};
    for (const name of Object.keys(loopEvents)) {
      video.addEventListener(name, () => {loopEvents[name] = Math.min(255, loopEvents[name] + 1);});
    }
    await event(video, 'seeked', () => {video.currentTime = 1.8;});
    check(Math.abs(video.currentTime - 1.8) < 0.3);
    await at('clip_loop_play');
    let loopTimer, wrapped, loopError;
    const looped = new Promise((resolve, reject) => {
      wrapped = () => {if(video.currentTime < 0.5)resolve();};
      loopError = () => {
        const code = video.error?.code;
        mediaError = Number.isInteger(code) && code >= 1 && code <= 4 ? code : 0;
        reject(fault('media_error'));
      };
      loopTimer = setTimeout(() => reject(fault('event_timeout')), 6000);
      // Arm before play(): the first wrap may occur before its playing event
      // and promise have both completed. No synthetic seek/replay is allowed.
      video.addEventListener('timeupdate', wrapped);
      video.addEventListener('error', loopError, {once: true});
    });
    try {
      await Promise.all([
        event(video, 'playing', () => video.play()).then(() => at('clip_loop_wrap')),
        looped,
      ]);
    } finally {
      clearTimeout(loopTimer); video.removeEventListener('timeupdate', wrapped); video.removeEventListener('error', loopError);
    }
    disposeMedia();
    await at('clip_close'); check(await request('closeCachedMedia', {sessionId: active}) === null);
    const closedClip = active; active = null;
    await at('clip_closed');
    check(await invoke('smoke_media_probe', {sessionId: closedClip, assetIndex: 4, closed: true}) === null);
    await mustRefuseBinary({...binaryArgs(clip), sessionId: closedClip});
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
