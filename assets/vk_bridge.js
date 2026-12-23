// VK Radio WebView2 Bridge — injected via AddScriptToExecuteOnDocumentCreatedAsync
// Multi-source live integration with VK Music (vk.com / vk.ru):
//   1) Live navigator.mediaSession + prototype hook (metadata, playbackState, native action handlers)
//   2) VK's internal window.getAudioPlayer() controller (classic & desktop web VK)
//   3) Detached HTMLMediaElement tracking + expanded DOM fallback + MutationObserver
//   4) Built-in VK Music audio-ad & promo guard (enabled by default; toggleable via adblock_on/off)
// Uses latest-changed-source-wins fusion so manual track switches in VK never freeze on stale metadata.
(function installVkRadioBridge(globalObj) {
  'use strict';

  const win = globalObj || window;
  try {
    if (win.top && win.top !== win) return;
  } catch {
    return;
  }
  if (win.__vkRadioBridgeInstalled) return;
  win.__vkRadioBridgeInstalled = true;

  const bridge = win.chrome && win.chrome.webview ? win.chrome.webview : null;
  function send(kind, data) {
    if (!bridge || typeof bridge.postMessage !== 'function') return;
    try {
      bridge.postMessage(Object.assign({ kind }, data || {}));
    } catch {
      // Ignore transient bridge errors during navigation.
    }
  }

  function decodeHtmlEntities(str) {
    if (!str || typeof str !== 'string') return '';
    return str
      .replace(/&amp;/g, '&')
      .replace(/&quot;/g, '"')
      .replace(/&#39;|&#039;|&apos;/g, "'")
      .replace(/&lt;/g, '<')
      .replace(/&gt;/g, '>')
      .replace(/&nbsp;/g, ' ')
      .replace(/\s+/g, ' ')
      .trim();
  }

  function pickBestArtwork(artworkList) {
    if (!Array.isArray(artworkList) || artworkList.length === 0) return '';
    let bestUrl = '';
    let bestArea = -1;
    for (const item of artworkList) {
      if (!item || typeof item.src !== 'string' || !item.src.startsWith('http')) continue;
      let area = 0;
      if (typeof item.sizes === 'string') {
        const m = item.sizes.match(/(\d+)\s*x\s*(\d+)/i);
        if (m) area = parseInt(m[1], 10) * parseInt(m[2], 10);
      }
      if (area >= bestArea) {
        bestArea = area;
        bestUrl = item.src;
      }
    }
    return bestUrl;
  }

  function parseVkCoverField(raw) {
    if (typeof raw !== 'string' || !raw) return '';
    const urls = raw.split(',').map(s => s.trim()).filter(s => s.startsWith('http'));
    if (urls.length === 0) return '';
    return urls[urls.length - 1];
  }

  function trackSig(t) {
    if (!t || (!t.title && !t.artist)) return '';
    return `${t.title}\t${t.artist}`;
  }

  const state = {
    radio: false,
    mode: 'off', // 'off' | 'arm' | 'live'
    art: false,
    autoMix: true,
    adBlock: true,
    playing: false,
    lastReportedPlaying: null,
    lastTrackKey: '',
    lastCoverUrl: '',
    lastAuthFlag: null,
    mediaSessionMeta: null,
    mediaSessionState: 'none',
    actionHandlers: Object.create(null),
    mediaElements: new Set(),
    lastActiveAudio: null,
    audioCtx: null,
    primeOsc: null,
    autoMixTimer: null,
    autoMixAttemptedForTurn: false,
    lastBySource: { api: '', ms: '', dom: '' },
    activeSource: '',
    domDebounceTimer: null,
    vkHooked: false,
    promoStyleInjected: false,
  };

  // ---- Built-in VK Music Audio Ad & Promo Guard ----
  function disabledAudioAdsConfig() {
    return { enabled: false, day_limit_reached: false, sections: [] };
  }

  function patchVkObject(vkObj) {
    if (!state.adBlock || !vkObj || typeof vkObj !== 'object') return;
    try {
      const desc = Object.getOwnPropertyDescriptor(vkObj, 'audioAdsConfig');
      if (!desc || desc.configurable) {
        Object.defineProperty(vkObj, 'audioAdsConfig', {
          configurable: true,
          enumerable: true,
          get() { return disabledAudioAdsConfig(); },
          set() {},
        });
      } else {
        vkObj.audioAdsConfig = disabledAudioAdsConfig();
      }
    } catch {}
    try {
      if (vkObj.adParams && typeof vkObj.adParams === 'object') {
        vkObj.adParams.ads_can_show = 0;
        vkObj.adParams.leftads = '';
      }
    } catch {}
  }

  function applyAdGuardTick() {
    if (!state.adBlock) return;
    try {
      win.audioAdsConfig = false;
      win.noAds = true;
      win.noAdsAtAll = true;
      win.no_left_ads = true;
      win.no_ads = true;
      win.hide_ad = true;
      win.__adsSet = () => {};
      win.__adsUpdate = () => {};
      if (win.vk && typeof win.vk === 'object') {
        patchVkObject(win.vk);
      }
      if (win.AdsLight && typeof win.AdsLight === 'object') {
        for (const k of Object.keys(win.AdsLight)) {
          if (typeof win.AdsLight[k] === 'function') {
            win.AdsLight[k] = () => {};
          }
        }
      }
      const ap = getVkAudioPlayer();
      if (ap && typeof ap.isAdPlaying === 'function' && ap.isAdPlaying()) {
        for (const el of state.mediaElements) {
          try {
            if (!el.paused && Number.isFinite(el.duration) && el.duration > 0) {
              el.muted = true;
              el.currentTime = el.duration;
            }
          } catch {}
        }
      }
    } catch {}
  }

  function installVkAdGuard() {
    if (!state.adBlock || state.vkHooked) return;
    state.vkHooked = true;
    try {
      let currentVk = win.vk;
      if (currentVk && typeof currentVk === 'object') {
        patchVkObject(currentVk);
      }
      const desc = Object.getOwnPropertyDescriptor(win, 'vk');
      if (!desc || desc.configurable) {
        Object.defineProperty(win, 'vk', {
          configurable: true,
          enumerable: true,
          get() { return currentVk; },
          set(val) {
            currentVk = val;
            patchVkObject(currentVk);
          },
        });
      }
    } catch {}
    applyAdGuardTick();
  }

  function injectPromoHideCss() {
    if (!state.adBlock || state.promoStyleInjected) return;
    try {
      const doc = win.document;
      const head = doc && (doc.head || doc.documentElement);
      if (!head || typeof doc.createElement !== 'function') return;
      const style = doc.createElement('style');
      style.id = 'vk-radio-adblock-css';
      style.textContent =
        '#ads_left, div._ads_block_data_w, .audio_promo, .audio_subscribe_promo, ' +
        '.audio_subscribe_promo__content, .CatalogBlock__subscription { display: none !important; }';
      head.appendChild(style);
      state.promoStyleInjected = true;
    } catch {}
  }

  // ---- Layer 1: Intercept navigator.mediaSession before VK scripts run ----
  function extractMediaMetadata(value) {
    if (!value || typeof value !== 'object') return null;
    const title = decodeHtmlEntities(String(value.title || ''));
    const artist = decodeHtmlEntities(String(value.artist || ''));
    const album = decodeHtmlEntities(String(value.album || ''));
    if (!title && !artist) return null;
    return {
      id: `${title}::${artist}`,
      title,
      artist,
      album,
      coverUrl: pickBestArtwork(value.artwork),
      source: 'ms',
    };
  }

  function hookMediaSession() {
    try {
      const msProto = win.MediaSession && win.MediaSession.prototype;
      const msObj = win.navigator && win.navigator.mediaSession;
      if (!msProto && !msObj) return;

      const targetProto = msProto || Object.getPrototypeOf(msObj);
      if (targetProto) {
        const metaDesc = Object.getOwnPropertyDescriptor(targetProto, 'metadata');
        if (metaDesc && metaDesc.set && metaDesc.configurable) {
          Object.defineProperty(targetProto, 'metadata', {
            configurable: true,
            enumerable: metaDesc.enumerable,
            get() {
              return metaDesc.get ? metaDesc.get.call(this) : state.mediaSessionMeta;
            },
            set(value) {
              state.mediaSessionMeta = extractMediaMetadata(value);
              try { metaDesc.set.call(this, value); } catch {}
              syncTrackAndState();
            },
          });
        }

        const pbDesc = Object.getOwnPropertyDescriptor(targetProto, 'playbackState');
        if (pbDesc && pbDesc.set && pbDesc.configurable) {
          Object.defineProperty(targetProto, 'playbackState', {
            configurable: true,
            enumerable: pbDesc.enumerable,
            get() {
              return pbDesc.get ? pbDesc.get.call(this) : state.mediaSessionState;
            },
            set(value) {
              state.mediaSessionState = String(value || 'none');
              try { pbDesc.set.call(this, value); } catch {}
              syncTrackAndState();
            },
          });
        }

        if (typeof targetProto.setActionHandler === 'function') {
          const origSetHandler = targetProto.setActionHandler;
          targetProto.setActionHandler = function (action, handler) {
            if (typeof action === 'string') {
              if (typeof handler === 'function') state.actionHandlers[action] = handler;
              else delete state.actionHandlers[action];
            }
            return origSetHandler.apply(this, arguments);
          };
        }
      }
    } catch {}
  }

  function readTrackFromMediaSession() {
    try {
      const liveMeta = win.navigator && win.navigator.mediaSession && win.navigator.mediaSession.metadata;
      const parsed = extractMediaMetadata(liveMeta);
      if (parsed) return parsed;
    } catch {}
    return state.mediaSessionMeta;
  }

  // ---- Layer 3a: Track all HTMLMediaElement instances (including detached new Audio()) ----
  function trackMediaElement(el) {
    if (!el || typeof el !== 'object') return;
    if (state.mediaElements.has(el)) return;
    if (state.mediaElements.size > 64) {
      for (const old of state.mediaElements) {
        if (old.paused || old.ended) state.mediaElements.delete(old);
        if (state.mediaElements.size <= 32) break;
      }
    }
    state.mediaElements.add(el);
    try {
      const onPlay = () => {
        state.lastActiveAudio = el;
        if (state.radio) {
          if (state.mode !== 'live') {
            try { el.muted = true; } catch {}
            setTimeout(() => {
              syncTrackAndState();
              if (state.radio && state.mode !== 'live') {
                try { el.pause(); } catch {}
              }
            }, 60);
          } else {
            try {
              if (el.muted) el.muted = false;
              if (typeof el.volume === 'number' && el.volume < 0.99) el.volume = 1.0;
            } catch {}
          }
        }
        syncTrackAndState();
      };
      const onMetaOrPause = () => syncTrackAndState();
      if (typeof el.addEventListener === 'function') {
        el.addEventListener('play', onPlay, true);
        el.addEventListener('playing', onPlay, true);
        el.addEventListener('loadedmetadata', onMetaOrPause, true);
        el.addEventListener('durationchange', onMetaOrPause, true);
        el.addEventListener('pause', onMetaOrPause, true);
        el.addEventListener('ended', onMetaOrPause, true);
      }
    } catch {}
  }

  function hookHtmlMediaElement() {
    try {
      const proto = win.HTMLMediaElement && win.HTMLMediaElement.prototype;
      if (!proto) return;
      if (typeof proto.play === 'function') {
        const origPlay = proto.play;
        proto.play = function () {
          trackMediaElement(this);
          state.lastActiveAudio = this;
          if (state.radio && state.mode !== 'live') {
            try { this.muted = true; } catch {}
            try { this.pause(); } catch {}
            setTimeout(syncTrackAndState, 40);
            return Promise.resolve();
          }
          if (state.radio) {
            try {
              if (this.muted) this.muted = false;
              if (typeof this.volume === 'number' && this.volume < 0.99) this.volume = 1.0;
            } catch {}
          }
          const res = origPlay.apply(this, arguments);
          syncTrackAndState();
          return res;
        };
      }
      if (typeof proto.pause === 'function') {
        const origPause = proto.pause;
        proto.pause = function () {
          trackMediaElement(this);
          const res = origPause.apply(this, arguments);
          syncTrackAndState();
          return res;
        };
      }
    } catch {}
  }

  // ---- Silent WebAudio prime() to wake WebView2's WASAPI audio session during 'arm' ----
  function primeAudioSession() {
    try {
      const Ctx = win.AudioContext || win.webkitAudioContext;
      if (!Ctx) return;
      if (!state.audioCtx) {
        const ctx = new Ctx();
        const osc = ctx.createOscillator();
        const gain = ctx.createGain();
        gain.gain.value = 1e-9;
        osc.connect(gain);
        gain.connect(ctx.destination);
        osc.start();
        state.audioCtx = ctx;
        state.primeOsc = osc;
      }
      if (state.audioCtx.state === 'suspended' && typeof state.audioCtx.resume === 'function') {
        state.audioCtx.resume().catch(() => {});
      }
    } catch (err) {
      send('error', { message: 'WebAudio prime failed: ' + String(err) });
    }
  }

  function suspendPrimeAudio() {
    try {
      if (state.audioCtx && state.audioCtx.state === 'running' && typeof state.audioCtx.suspend === 'function') {
        state.audioCtx.suspend().catch(() => {});
      }
    } catch {}
  }

  // ---- Layer 2: VK internal AudioPlayer helper ----
  function getVkAudioPlayer() {
    try {
      if (typeof win.getAudioPlayer === 'function') {
        const ap = win.getAudioPlayer();
        if (ap && typeof ap === 'object') return ap;
      }
      if (win.ap && typeof win.ap === 'object' && typeof win.ap.play === 'function') {
        return win.ap;
      }
    } catch {}
    return null;
  }

  function readTrackFromVkApi() {
    try {
      const ap = getVkAudioPlayer();
      if (!ap || typeof ap.getCurrentAudio !== 'function') return null;
      const cur = ap.getCurrentAudio();
      if (!Array.isArray(cur) || cur.length < 5) return null;
      const ownerId = cur[1] != null ? String(cur[1]) : '';
      const audioId = cur[0] != null ? String(cur[0]) : '';
      const title = decodeHtmlEntities(String(cur[3] || ''));
      const artist = decodeHtmlEntities(String(cur[4] || ''));
      if (!title && !artist) return null;
      let coverUrl = '';
      if (cur.length > 14 && typeof cur[14] === 'string') {
        coverUrl = parseVkCoverField(cur[14]);
      }
      return {
        id: ownerId && audioId ? `${ownerId}_${audioId}` : `${title}::${artist}`,
        title,
        artist,
        album: '',
        coverUrl,
        source: 'api',
      };
    } catch {
      return null;
    }
  }

  // ---- Layer 3b: Expanded DOM fallback ----
  function queryFirstText(selectors) {
    const doc = win.document;
    if (!doc || typeof doc.querySelector !== 'function') return '';
    for (const sel of selectors) {
      try {
        const el = doc.querySelector(sel);
        if (el && el.textContent) {
          const text = decodeHtmlEntities(el.textContent);
          if (text) return text;
        }
      } catch {}
    }
    return '';
  }

  function readTrackFromDom() {
    let title = queryFirstText([
      '.audio_page_player_title_song_value',
      '.audio_page_player_title_song',
      '[data-testid="audio-player-track-title"]',
      '[data-testid*="player" i] [class*="title" i]',
      '[class*="AudioPlayer" i] [class*="trackTitle" i]',
      '[class*="AudioPlayer" i] [class*="title" i]',
      '.audio_row_current .audio_row__title_inner_text',
      '.audio_row--playing .audio_row__title_inner_text',
      '.top_audio_player_title',
    ]);
    let artist = queryFirstText([
      '.audio_page_player_title_performer a',
      '.audio_page_player_title_performer',
      '[data-testid="audio-player-track-artist"]',
      '[data-testid*="player" i] [class*="artist" i]',
      '[data-testid*="player" i] [class*="subtitle" i]',
      '[class*="AudioPlayer" i] [class*="artist" i]',
      '[class*="AudioPlayer" i] [class*="performer" i]',
      '[class*="AudioPlayer" i] [class*="author" i]',
      '.audio_row_current .audio_row__performers',
      '.audio_row--playing .audio_row__performers',
    ]);

    if (!artist && title) {
      const sep = title.match(/^(.+?)\s+[–—-]\s+(.+)$/);
      if (sep) {
        artist = sep[1].trim();
        title = sep[2].trim();
      }
    }
    if (!title && !artist) return null;

    let coverUrl = '';
    try {
      const doc = win.document;
      const img = doc && doc.querySelector(
        '.audio_page_player_cover img, [data-testid="audio-player-cover"] img, .top_audio_player_img img, .audio_row_current img'
      );
      if (img && img.src && img.src.startsWith('http')) coverUrl = img.src;
    } catch {}
    return {
      id: `${title}::${artist}`,
      title,
      artist,
      album: '',
      coverUrl,
      source: 'dom',
    };
  }

  function readCurrentTrack() {
    const api = readTrackFromVkApi();
    const ms = readTrackFromMediaSession();
    const dom = readTrackFromDom();

    const sigApi = trackSig(api);
    const sigMs = trackSig(ms);
    const sigDom = trackSig(dom);

    const apiChanged = Boolean(sigApi && sigApi !== state.lastBySource.api);
    const msChanged = Boolean(sigMs && sigMs !== state.lastBySource.ms);
    const domChanged = Boolean(sigDom && sigDom !== state.lastBySource.dom);

    if (sigApi) state.lastBySource.api = sigApi;
    if (sigMs) state.lastBySource.ms = sigMs;
    if (sigDom) state.lastBySource.dom = sigDom;

    let chosen = null;
    if (apiChanged) chosen = api;
    else if (msChanged) chosen = ms;
    else if (domChanged) chosen = dom;
    else if (state.activeSource === 'api' && api) chosen = api;
    else if (state.activeSource === 'ms' && ms) chosen = ms;
    else if (state.activeSource === 'dom' && dom) chosen = dom;
    else chosen = api || ms || dom;

    if (!chosen) return null;
    state.activeSource = chosen.source;

    const chosenSig = trackSig(chosen);
    const matchingMs = ms && trackSig(ms) === chosenSig ? ms : null;
    const matchingApi = api && trackSig(api) === chosenSig ? api : null;
    const matchingDom = dom && trackSig(dom) === chosenSig ? dom : null;

    const id = (matchingApi && matchingApi.id) || chosen.id;
    const album = (matchingMs && matchingMs.album) || chosen.album || '';
    const coverUrl =
      chosen.coverUrl ||
      (matchingMs && matchingMs.coverUrl) ||
      (matchingApi && matchingApi.coverUrl) ||
      (matchingDom && matchingDom.coverUrl) ||
      '';

    return { id, title: chosen.title, artist: chosen.artist, album, coverUrl, source: chosen.source };
  }

  function isActuallyPlaying() {
    for (const el of state.mediaElements) {
      try {
        if (!el.paused && !el.ended && (el.readyState == null || el.readyState >= 2 || el.currentTime > 0)) {
          return true;
        }
      } catch {}
    }
    try {
      const doc = win.document;
      if (doc && typeof doc.querySelectorAll === 'function') {
        for (const el of doc.querySelectorAll('audio')) {
          trackMediaElement(el);
          if (!el.paused && !el.ended) return true;
        }
      }
    } catch {}
    try {
      const ap = getVkAudioPlayer();
      if (ap && typeof ap.isPlaying === 'function' && ap.isPlaying()) return true;
    } catch {}
    try {
      const livePb = win.navigator && win.navigator.mediaSession && win.navigator.mediaSession.playbackState;
      if (livePb === 'playing') return true;
    } catch {}
    if (state.mediaSessionState === 'playing') return true;
    return false;
  }

  function isAuthPage() {
    try {
      const loc = win.location;
      const host = (loc && loc.hostname || '').toLowerCase();
      const path = (loc && loc.pathname || '').toLowerCase();
      if (host.startsWith('id.vk.') || host.startsWith('login.vk.') || host.startsWith('oauth.vk.')) return true;
      if (path.startsWith('/login') || path.startsWith('/auth')) return true;
      const doc = win.document;
      if (doc && doc.querySelector) {
        const hasAuthShell = Boolean(
          doc.querySelector(
            '.top_audio_player, .audio_page_player, [data-testid*="audio"], .AudioSection, #audio_page, #side_bar, #top_profile_link, .TopNavBtn__profileLink, [data-testid="leftmenu"]'
          )
        );
        if (!hasAuthShell) {
          const hasLoginForm = Boolean(
            doc.querySelector(
              '#index_login, form[action*="login"], input[name="login"], [data-testid="enter-password"], .VkIdForm, .vkc__AuthRoot, [class*="VkIdForm"], [class*="QrCode" i]'
            )
          );
          if (hasLoginForm) return true;
          const bodyText = String(doc.body && doc.body.textContent || '');
          if (/Вход ВКонтакте|Войти другим способом|Sign in to VK/i.test(bodyText)) return true;
        }
      }
    } catch {}
    return false;
  }

  function syncTrackAndState() {
    applyAdGuardTick();
    const auth = isAuthPage();
    if (auth !== state.lastAuthFlag) {
      state.lastAuthFlag = auth;
      if (auth) {
        send('auth_needed', { url: String(win.location && win.location.href || '') });
      } else if (win.location && /(^|\.)vk\.(com|ru)$/i.test(win.location.hostname || '')) {
        send('logged_in', { url: String(win.location.href || '') });
      }
    }

    const playing = isActuallyPlaying();
    state.playing = playing;
    if (playing !== state.lastReportedPlaying) {
      state.lastReportedPlaying = playing;
      send('state', { playing });
    }

    const track = readCurrentTrack();
    if (track) {
      const trackKey = `${track.title}\t${track.artist}\t${track.album}`;
      if (trackKey !== state.lastTrackKey) {
        state.lastTrackKey = trackKey;
        state.lastCoverUrl = '';
        send('track', {
          id: track.id.slice(0, 180),
          title: track.title.slice(0, 240),
          artist: track.artist.slice(0, 240),
          album: track.album.slice(0, 240),
          source: track.source || '',
        });
      }
      if (state.art && track.coverUrl && track.coverUrl !== state.lastCoverUrl) {
        state.lastCoverUrl = track.coverUrl;
        send('cover_url', { id: track.id.slice(0, 180), url: track.coverUrl });
      }
    }
  }

  // ---- Action helpers (Play, Pause, Next, Prev, VK Mix / Моя волна) ----
  function clickFirst(selectors) {
    const doc = win.document;
    if (!doc) return false;
    for (const sel of selectors) {
      try {
        const el = doc.querySelector(sel);
        if (el && typeof el.click === 'function') {
          el.click();
          return true;
        }
      } catch {}
    }
    return false;
  }

  function clickButtonByText(patterns) {
    const doc = win.document;
    if (!doc || typeof doc.querySelectorAll !== 'function') return false;
    const candidates = doc.querySelectorAll('button, [role="button"], a');
    for (const el of candidates) {
      const text = decodeHtmlEntities(
        (el.getAttribute && (el.getAttribute('aria-label') || el.getAttribute('title')) || '') +
        ' ' + (el.textContent || '')
      );
      if (!text) continue;
      for (const re of patterns) {
        if (re.test(text)) {
          try { el.click(); return true; } catch {}
        }
      }
    }
    return false;
  }

  function ensureFullInternalVolume() {
    try {
      const ap = getVkAudioPlayer();
      if (ap && typeof ap.setVolume === 'function') {
        if (typeof ap.getVolume !== 'function' || ap.getVolume() < 0.99) ap.setVolume(1);
      }
    } catch {}
    for (const el of state.mediaElements) {
      try {
        if (el.muted) el.muted = false;
        if (typeof el.volume === 'number' && el.volume < 0.99) el.volume = 1.0;
      } catch {}
    }
  }

  function triggerPause() {
    let acted = false;
    if (typeof state.actionHandlers.pause === 'function') {
      try { state.actionHandlers.pause({ action: 'pause' }); acted = true; } catch {}
    }
    try {
      const ap = getVkAudioPlayer();
      if (ap && typeof ap.pause === 'function' && (!ap.isPlaying || ap.isPlaying())) {
        ap.pause();
        acted = true;
      }
    } catch {}
    for (const el of state.mediaElements) {
      try {
        el.muted = true;
        if (!el.paused) { el.pause(); acted = true; }
      } catch {}
    }
    if (!acted && isActuallyPlaying()) {
      clickFirst([
        '.top_audio_player_playing .top_audio_player_play',
        '.audio_page_player_playing .audio_page_player_play',
        'button[aria-label*="Пауза" i]',
        'button[aria-label*="Pause" i]',
        '[data-testid*="pause" i]',
      ]);
    }
    syncTrackAndState();
  }

  function triggerStartMix() {
    const clickedMix = clickFirst([
      '[data-testid*="vkmix" i] button',
      '[data-testid*="vk_mix" i] button',
      '[data-testid*="my_wave" i] button',
      '[class*="VkMix" i] button',
      '[class*="vkmix" i] button',
      '.CatalogBlock__my_wave button',
      '.audio_section_vkmix button',
    ]) || clickButtonByText([
      /vk\s*микс/i,
      /моя\s*волна/i,
      /vk\s*mix/i,
      /слушать\s*микс/i,
      /запустить\s*микс/i,
    ]);
    if (clickedMix) return true;

    return clickFirst([
      '.audio_row .audio_row__play_btn',
      '.audio_row_with_cover .audio_row__play_btn',
      '[data-testid="audio-row"] button',
      '.audio_page_player_play',
      '.top_audio_player_play',
    ]);
  }

  function scheduleAutoMixRetries(attempt) {
    clearTimeout(state.autoMixTimer);
    if (!state.autoMix || state.mode !== 'live' || attempt >= 6) return;
    const delay = attempt === 0 ? 900 : 1200;
    state.autoMixTimer = setTimeout(() => {
      if (state.mode !== 'live' || isAuthPage()) return;
      if (isActuallyPlaying()) {
        state.autoMixAttemptedForTurn = true;
        syncTrackAndState();
        return;
      }
      triggerStartMix();
      setTimeout(() => {
        syncTrackAndState();
        if (state.mode === 'live' && !isActuallyPlaying() && !isAuthPage()) {
          scheduleAutoMixRetries(attempt + 1);
        } else {
          state.autoMixAttemptedForTurn = true;
        }
      }, 600);
    }, delay);
  }

  function triggerPlay(allowAutoMix) {
    ensureFullInternalVolume();
    if (isActuallyPlaying()) {
      syncTrackAndState();
      return true;
    }

    let acted = false;
    if (typeof state.actionHandlers.play === 'function') {
      try { state.actionHandlers.play({ action: 'play' }); acted = true; } catch {}
    }
    if (!acted) {
      try {
        const ap = getVkAudioPlayer();
        if (ap && typeof ap.play === 'function') {
          const cur = typeof ap.getCurrentAudio === 'function' ? ap.getCurrentAudio() : null;
          if (cur) {
            ap.play();
            acted = true;
          }
        }
      } catch {}
    }
    if (!acted && state.lastActiveAudio && state.lastActiveAudio.src) {
      try {
        const p = state.lastActiveAudio.play();
        if (p && typeof p.catch === 'function') p.catch(() => {});
        acted = true;
      } catch {}
    }
    if (!acted) {
      acted = clickFirst([
        '.audio_page_player_play',
        '.top_audio_player_play',
        'button[aria-label*="Воспроизвести" i]',
        'button[aria-label*="Play" i]',
        '[data-testid*="play" i]',
      ]);
    }

    if (allowAutoMix && state.autoMix && !state.autoMixAttemptedForTurn) {
      scheduleAutoMixRetries(0);
    }
    setTimeout(syncTrackAndState, 250);
    return acted;
  }

  function triggerNext() {
    ensureFullInternalVolume();
    if (typeof state.actionHandlers.nexttrack === 'function') {
      try { state.actionHandlers.nexttrack({ action: 'nexttrack' }); setTimeout(syncTrackAndState, 250); return true; } catch {}
    }
    try {
      const ap = getVkAudioPlayer();
      if (ap && typeof ap.playNext === 'function') {
        ap.playNext();
        setTimeout(syncTrackAndState, 250);
        return true;
      }
    } catch {}
    const ok = clickFirst([
      '.audio_page_player_next',
      '.top_audio_player_next',
      '[data-testid*="next" i]',
      'button[aria-label*="Следующ" i]',
      'button[aria-label*="Next" i]',
    ]);
    setTimeout(syncTrackAndState, 250);
    return ok;
  }

  function triggerPrev() {
    ensureFullInternalVolume();
    if (typeof state.actionHandlers.previoustrack === 'function') {
      try { state.actionHandlers.previoustrack({ action: 'previoustrack' }); setTimeout(syncTrackAndState, 250); return true; } catch {}
    }
    try {
      const ap = getVkAudioPlayer();
      if (ap && typeof ap.playPrev === 'function') {
        ap.playPrev();
        setTimeout(syncTrackAndState, 250);
        return true;
      }
    } catch {}
    const ok = clickFirst([
      '.audio_page_player_prev',
      '.top_audio_player_prev',
      '[data-testid*="prev" i]',
      'button[aria-label*="Предыдущ" i]',
      'button[aria-label*="Previous" i]',
    ]);
    setTimeout(syncTrackAndState, 250);
    return ok;
  }

  // ---- Command dispatcher from VKPlayer.exe ----
  function handleCommand(raw) {
    const cmd = typeof raw === 'string' ? raw.trim() : '';
    switch (cmd) {
      case 'radio':
        state.radio = true;
        if (state.mode !== 'live') triggerPause();
        break;
      case 'preview':
        state.radio = false;
        break;
      case 'art':
        state.art = true;
        state.lastCoverUrl = '';
        syncTrackAndState();
        break;
      case 'auto_mix_on':
        state.autoMix = true;
        break;
      case 'auto_mix_off':
        state.autoMix = false;
        break;
      case 'adblock_on':
        state.adBlock = true;
        installVkAdGuard();
        injectPromoHideCss();
        break;
      case 'adblock_off':
        state.adBlock = false;
        try {
          const el = win.document && win.document.getElementById && win.document.getElementById('vk-radio-adblock-css');
          if (el && el.remove) el.remove();
          state.promoStyleInjected = false;
        } catch {}
        break;
      case 'arm':
        state.mode = 'arm';
        clearTimeout(state.autoMixTimer);
        primeAudioSession();
        if (state.radio) triggerPause();
        break;
      case 'live':
        state.mode = 'live';
        state.autoMixAttemptedForTurn = false;
        state.lastTrackKey = '';
        state.lastCoverUrl = '';
        primeAudioSession();
        if (state.radio) triggerPlay(true);
        syncTrackAndState();
        setTimeout(syncTrackAndState, 350);
        break;
      case 'off':
        state.mode = 'off';
        clearTimeout(state.autoMixTimer);
        suspendPrimeAudio();
        if (state.radio) triggerPause();
        break;
      case 'next':
        if (!state.radio || state.mode === 'live') triggerNext();
        break;
      case 'prev':
        if (!state.radio || state.mode === 'live') triggerPrev();
        break;
      case 'force_next':
        triggerNext();
        break;
      case 'force_prev':
        triggerPrev();
        break;
      case 'start_mix':
        ensureFullInternalVolume();
        triggerStartMix();
        break;
      case 'volume_max':
        ensureFullInternalVolume();
        break;
      default:
        break;
    }
  }

  function installDomObserver() {
    try {
      const MO = win.MutationObserver;
      const body = win.document && win.document.body;
      if (!MO || !body) return;
      const observer = new MO(() => {
        if (state.domDebounceTimer) return;
        state.domDebounceTimer = setTimeout(() => {
          state.domDebounceTimer = null;
          syncTrackAndState();
        }, 180);
      });
      observer.observe(body, { childList: true, subtree: true, characterData: true });
    } catch {}
  }

  installVkAdGuard();
  hookMediaSession();
  hookHtmlMediaElement();

  if (bridge && typeof bridge.addEventListener === 'function') {
    bridge.addEventListener('message', (ev) => {
      handleCommand(typeof ev.data === 'string' ? ev.data : (ev.data && ev.data.cmd));
    });
  }

  function boot() {
    send('boot', { url: String(win.location && win.location.href || '') });
    send('ready', {});
    injectPromoHideCss();
    installDomObserver();
    syncTrackAndState();
  }

  if (win.document && win.document.readyState === 'loading') {
    win.document.addEventListener('DOMContentLoaded', boot, { once: true });
  } else {
    boot();
  }

  if (typeof win.setInterval === 'function') {
    win.setInterval(() => {
      syncTrackAndState();
      if (state.radio && state.mode === 'live' && state.playing) {
        ensureFullInternalVolume();
      }
    }, 250);
  }

  // Expose internal API for automated Node.js unit tests.
  win.__vkRadioBridge = {
    state,
    handleCommand,
    syncTrackAndState,
    readCurrentTrack,
    triggerPlay,
    triggerPause,
    triggerNext,
    triggerPrev,
    triggerStartMix,
    decodeHtmlEntities,
    pickBestArtwork,
  };
})(typeof window !== 'undefined' ? window : globalThis);
