// Cola entre o app em Rust/WebAssembly e o SDK oficial do LiveKit (livekit-client).
// O SDK só é baixado quando a pessoa entra numa call (o site abre mais leve).
(function () {
  let room = null;
  let loading = null;
  function loadSdk() {
    if (window.LivekitClient) return Promise.resolve();
    if (!loading) {
      loading = new Promise((ok, fail) => {
        const s = document.createElement('script');
        s.src = '/app/livekit-client.umd.js';
        s.onload = ok;
        s.onerror = () => fail(new Error('não consegui carregar o SDK de voz'));
        document.head.appendChild(s);
      });
    }
    return loading;
  }
  const sink = () => document.getElementById('audio-sink');
  window.NovinhoVoice = {
    async join(url, token, withMic) {
      await loadSdk();
      const L = window.LivekitClient;
      if (room) await this.leave();
      this._session(true);
      const E = L.RoomEvent;
      room = new L.Room({ adaptiveStream: true, dynacast: true });
      room.on(E.TrackSubscribed, (track, pub, p) => {
        // o SDK reaproveita os <audio> soltos: a marca de "som da transmissão" é sempre refeita
        if (track.kind === 'audio') { const a = track.attach(); a._track = track; a._who = p.identity; if (pub.source === L.Track.Source.ScreenShareAudio) a.dataset.tela = '1'; else delete a.dataset.tela; this._sound(a); sink().appendChild(a); }
        this.place();
      });
      room.on(E.TrackUnsubscribed, (track) => {
        track.detach().forEach((e) => e.remove());
        sink().querySelectorAll('audio').forEach((a) => { if (a._track === track) a.remove(); });
        this.place();
      });
      const sync = () => { this.sync(); this.place(); };
      room.on(E.TrackPublished, sync);
      room.on(E.ParticipantConnected, sync);
      // quem eu assistia parou de transmitir ou saiu da call
      room.on(E.TrackUnpublished, (pub, p) => { if (pub.source === L.Track.Source.ScreenShare && p.identity === this._watch) this.unwatch(); });
      room.on(E.ParticipantDisconnected, (p) => {
        if (p.identity === this._watch) this.unwatch();
        if (this._watchers.delete(p.identity) && this._share) this._cue(false);
      });
      // aviso de quem começou ou parou de assistir à minha transmissão (o mesmo recado do app de PC)
      room.on(E.DataReceived, (data, p, _kind, topic) => {
        if (topic !== 'watch' || !p) return;
        if (data[0] === 49) { if (this._share && !this._watchers.has(p.identity)) { this._watchers.add(p.identity); this._cue(true); } }
        else if (this._watchers.delete(p.identity)) this._cue(false);
      });
      // a transmissão só é baixada quando a pessoa pede para assistir; o resto entra sozinho (sync)
      try { await room.connect(url, token, { autoSubscribe: false }); } catch (e) {
        // não ligou: não deixa nada aberto por trás
        try { await this.leave(); } catch (_) {}
        throw 'o servidor de voz não respondeu.';
      }
      this.sync();
      const P = window.NovinhoUI.pref, out = P('out', '');
      if (out) { try { await room.switchActiveDevice('audiooutput', out); } catch (e) {} }
      this._mic = !!withMic;
      // sem microfone (permissão negada, por exemplo) a pessoa entra só para ouvir
      if (withMic) try { await room.localParticipant.setMicrophoneEnabled(true, this.micOpts()); } catch (e) { this._mic = false; return false; }
      return true;
    },
    // opções do microfone escolhidas em Configurações > Voz e vídeo
    micOpts() {
      const P = window.NovinhoUI.pref, mic = P('mic', '');
      const o = { echoCancellation: P('echo', '1') === '1', noiseSuppression: P('noise', '1') === '1', autoGainControl: P('agc', '1') === '1' };
      if (mic) o.deviceId = mic;
      return o;
    },
    // troca o aparelho na hora, se estiver numa call
    async switchDevice(kind, id) { if (room && id) { try { await room.switchActiveDevice(kind, id); } catch (e) {} } },
    setVolume(v) { this._vol = v; this._sounds(); },
    inCall() { return !!room; },
    // iPhone: mantém o som em modo de ligação do começo ao fim da call, mesmo com o microfone mudo
    _session(on) { try { if (navigator.audioSession) navigator.audioSession.type = on ? 'play-and-record' : 'auto'; } catch (e) {} },
    // o aparelho (e não a pessoa) cortou o microfone? O iPhone faz isso quando se troca de app.
    // Só vale depois de 1 s, para um corte rápido não piscar o ícone de mudo.
    micCut() {
      if (!room || !this._mic || this._micOk()) { this._cutAt = 0; return false; }
      this._cutAt = this._cutAt || Date.now();
      return Date.now() - this._cutAt >= 1000;
    },
    _micPub() { return room.localParticipant.getTrackPublication(window.LivekitClient.Track.Source.Microphone); },
    _micOk() {
      const p = this._micPub(), t = p && p.track && !p.track.isMuted ? p.track.mediaStreamTrack : null;
      return !!t && !t.muted && t.readyState === 'live';
    },
    // voltou para o Novinho e o aparelho não devolveu o microfone sozinho: pede de novo.
    // O SDK só faz isso com vídeo, não com o microfone.
    async _micBack() {
      for (const ms of [1200, 3000]) {
        await new Promise((ok) => setTimeout(ok, ms));
        if (!room || !this._mic || !this.visible() || this._micOk()) return;
        const p = this._micPub();
        try {
          if (p && p.track && !p.track.isMuted) await p.track.restartTrack(this.micOpts());
          else await room.localParticipant.setMicrophoneEnabled(true, this.micOpts());
          // devolve o envio que o SDK pausa depois de 5 s sem microfone
          const t = this._micPub(); if (t && t.track) await t.track.resumeUpstream();
        } catch (e) {}
      }
    },
    // a página está à vista? (a pessoa voltou para o Novinho)
    visible() { return document.visibilityState !== 'hidden'; },
    async mute(m) { this._mic = !m; if (room) await room.localParticipant.setMicrophoneEnabled(!m, m ? undefined : this.micOpts()); },
    deaf(d) { this._deaf = d; this._sounds(); },
    // recado na sala de voz que o app de PC lê para mostrar quem está mudo ("m") ou sem som ("d").
    // Um envio por vez, sempre com o valor mais novo; se falhar, o aviso de 8 em 8 s tenta de novo.
    async state(m, d) {
      this._meta = (m ? 'm' : '') + (d ? 'd' : '') || '-'; // a sala ignora recado vazio, por isso o traço
      if (this._metaBusy) return;
      this._metaBusy = true;
      try {
        while (room && (room._recado || '-') !== this._meta) {
          const r = room, v = this._meta;
          await r.localParticipant.setMetadata(v);
          r._recado = v;
        }
      } catch (e) {}
      this._metaBusy = false;
    },
    // pessoas (ids separados por vírgula) que não devo ouvir: mutadas por moderador ou "só para mim"
    hush(ids) { if (ids !== this._hushed) { this._hushed = ids; this._sounds(); } },
    _isHushed(a) { return !a.dataset.tela && !!this._hushed && this._hushed.split(',').includes(a._who); },
    // volume e mudo de cada som: o da transmissão tem um mudo só dele
    _sound(a) { a.muted = !!this._deaf || (!!a.dataset.tela && !!this._quiet) || this._isHushed(a); a.volume = this._vol ?? Number(window.NovinhoUI.pref('outvol', '100')) / 100; },
    _sounds() { sink().querySelectorAll('audio').forEach((a) => this._sound(a)); },
    async camera(on) { const c = window.NovinhoUI.pref('cam', ''); if (room) await room.localParticipant.setCameraEnabled(on, on && c ? { deviceId: c } : undefined); },
    // ---- transmissão de tela ----
    _watch: '',
    _watchers: new Set(),
    // o navegador deixa capturar a tela? (computador sim; iPhone só no iOS 27 ou mais novo; Android não)
    canShare() { return !!(navigator.mediaDevices && typeof navigator.mediaDevices.getDisplayMedia === 'function'); },
    sharing() { return !!this._share; },
    // começa ou para de transmitir. "" = ok, "cancel" = a pessoa desistiu, senão a mensagem de erro
    async screen(on) {
      if (!on) { await this._stopShare(); return ''; }
      if (!room) return 'entre numa call primeiro.';
      if (this._share || this._asking) return this._share ? '' : 'cancel';
      const r = room, L = window.LivekitClient, md = navigator.mediaDevices;
      const sup = md.getSupportedConstraints ? md.getSupportedConstraints() : {};
      // sem isto, transmitir a tela inteira com som devolveria a voz dos outros para a própria call
      const own = !!sup.restrictOwnAudio, touch = matchMedia('(pointer: coarse)').matches;
      const audio = { echoCancellation: false, noiseSuppression: false, autoGainControl: false };
      if (own) audio.restrictOwnAudio = true;
      let st;
      this._asking = true;
      try {
        // mesmo padrão do app de PC: 720p, 30 quadros, até 2,5 Mbps (tela em pé do celular: 1280 de altura)
        st = await md.getDisplayMedia({
          video: { width: { max: 1280 }, height: { max: touch ? 1280 : 720 }, frameRate: { max: 30 } },
          audio, selfBrowserSurface: 'exclude', surfaceSwitching: 'include', systemAudio: own ? 'include' : 'exclude',
        });
      } catch (e) {
        if (e.name === 'AbortError' || (e.name === 'NotAllowedError' && !/system/i.test(e.message))) return 'cancel';
        return e.name === 'NotAllowedError' ? 'o sistema bloqueou a gravação de tela deste navegador.' : (e.message || e.name);
      } finally { this._asking = false; }
      const stop = () => st.getTracks().forEach((t) => t.stop());
      // saiu da call enquanto escolhia a tela
      if (room !== r) { stop(); return 'cancel'; }
      const v = st.getVideoTracks()[0], a = st.getAudioTracks()[0], S = L.Track.Source;
      if (!v) { stop(); return 'nenhuma imagem para transmitir.'; }
      const share = { st, v, a };
      this._share = share;
      this._watchers.clear();
      // "Parar de compartilhar" do navegador, janela fechada ou o celular encerrando a gravação
      v.addEventListener('ended', () => { if (this._share === share) this._stopShare(); });
      try {
        v.contentHint = 'motion';
        await r.localParticipant.publishTrack(v, { source: S.ScreenShare, name: 'tela', simulcast: false, screenShareEncoding: { maxBitrate: 2500000, maxFramerate: 30 }, degradationPreference: 'maintain-framerate' });
        if (a && this._share === share) await r.localParticipant.publishTrack(a, { source: S.ScreenShareAudio, name: 'tela-audio', dtx: false, red: false, audioPreset: L.AudioPresets.musicStereo });
      } catch (e) {
        if (this._share === share) await this._stopShare(); else stop();
        return e.message || 'falha ao enviar a tela.';
      }
      // parou no meio da publicação: não deixa nada no ar
      if (this._share !== share) { await this._drop(r, share); return 'cancel'; }
      this.place();
      return '';
    },
    async _drop(r, share) {
      share.st.getTracks().forEach((t) => t.stop());
      for (const t of [share.v, share.a]) if (t) { try { await r.localParticipant.unpublishTrack(t, true); } catch (e) {} }
    },
    async _stopShare() {
      const share = this._share; if (!share) return;
      this._share = null;
      this._watchers.clear();
      if (room && this._watch === room.localParticipant.identity) this.unwatch();
      if (room) await this._drop(room, share); else share.st.getTracks().forEach((t) => t.stop());
      this.place();
    },
    // som curto quando alguém começa (sobe) ou para (desce) de assistir
    _cue(up) {
      if (this._deaf) return;
      try {
        const c = new (window.AudioContext || window.webkitAudioContext)();
        (up ? [660, 880] : [880, 660]).forEach((f, i) => { const o = c.createOscillator(), g = c.createGain(), t = c.currentTime + i * 0.09; o.frequency.value = f; g.gain.setValueAtTime(0.06, t); g.gain.exponentialRampToValueAtTime(0.001, t + 0.12); o.connect(g); g.connect(c.destination); o.start(t); o.stop(t + 0.13); });
        setTimeout(() => c.close(), 600);
      } catch (e) {}
    },
    // assina tudo de todos, menos a tela (e o som dela), que só vem de quem eu assisto
    sync() {
      if (!room) return;
      const S = window.LivekitClient.Track.Source;
      room.remoteParticipants.forEach((p) => p.trackPublications.forEach((pub) => {
        const tela = pub.source === S.ScreenShare || pub.source === S.ScreenShareAudio;
        const want = !tela || p.identity === this._watch;
        if (pub._want !== want) { pub._want = want; pub.setSubscribed(want); }
      }));
    },
    _tell(id, on) {
      if (!room || id === room.localParticipant.identity) return;
      room.localParticipant.publishData(new Uint8Array([on ? 49 : 48]), { reliable: true, topic: 'watch', destinationIdentities: [id] }).catch(() => {});
    },
    watch(id) {
      if (!room || this._watch === id) return;
      if (this._watch) this.unwatch();
      this._watch = id; this._quiet = false;
      this.sync(); this._tell(id, true); this.place();
      // ainda dentro do toque: libera o som no iPhone
      room.startAudio().catch(() => {});
    },
    unwatch() {
      const id = this._watch; if (!id) return;
      this._watch = '';
      this.sync(); this._tell(id, false); this.place();
      if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
      const s = document.getElementById('stage'); if (s) s.classList.remove('fs');
    },
    watching() { return this._watch; },
    quiet(q) { this._quiet = q; this._sounds(); },
    // tela cheia: a caixa toda onde o navegador deixa; no iPhone, o vídeo no modo do próprio aparelho
    async full() {
      const s = document.getElementById('stage'); if (!s) return;
      const v = s.querySelector('video');
      if (document.fullscreenElement) return document.exitFullscreen().catch(() => {});
      if (s.classList.contains('fs')) return s.classList.remove('fs');
      if (s.requestFullscreen) { try { await s.requestFullscreen(); return; } catch (e) {} }
      if (v && v.webkitEnterFullscreen) { try { v.webkitEnterFullscreen(); return; } catch (e) {} }
      s.classList.add('fs');
    },
    // toque no vídeo: retoma se o celular segurou a reprodução (modo de economia de bateria)
    resume() { const v = document.querySelector('#stage video'); if (v && v.paused) v.play().catch(() => {}); if (room) room.startAudio().catch(() => {}); },
    // põe `track` dentro de `el` (ou tira o que havia). O Leptos deixa um comentário dentro da div
    // vazia: por isso procura um <video>, e não o primeiro filho.
    _put(el, track) {
      if (!el) return;
      const has = el.querySelector('video');
      if (has && el._track === track) return;
      if (has) { if (el._track) el._track.detach(has); has.remove(); }
      el._track = track;
      if (!track) return;
      const v = track.attach();
      v.muted = true; v.playsInline = true; v.autoplay = true;
      // o iPhone pausa o vídeo ao sair da tela cheia dele
      v.addEventListener('webkitendfullscreen', () => setTimeout(() => v.play().catch(() => {}), 50));
      el.appendChild(v);
    },
    // encaixa as câmeras nos quadrinhos e a transmissão assistida no palco
    place() {
      if (!room) return;
      const S = window.LivekitClient.Track.Source;
      const track = (p, src) => { const pub = p && p.getTrackPublication(src); return pub && pub.track && !pub.isMuted ? pub.track : null; };
      const all = [room.localParticipant, ...room.remoteParticipants.values()];
      all.forEach((p) => {
        const cam = track(p, S.Camera), tela = track(p, S.ScreenShare);
        // quadrinhos que a tela redesenhou: solta os vídeos que ficaram para trás
        [cam, tela].forEach((t) => t && [...t.attachedElements].forEach((e) => { if (!e.isConnected) t.detach(e); }));
        this._put(document.getElementById('vid-' + p.identity), cam);
      });
      this._put(document.getElementById('stage-vid'), track(all.find((p) => p.identity === this._watch), S.ScreenShare));
    },
    // quem está falando agora (ids separados por vírgula); também confere vídeos e assinaturas
    speaking() {
      if (!room) return '';
      this.sync(); this.place();
      return [room.localParticipant, ...room.remoteParticipants.values()].filter((p) => p.isSpeaking).map((p) => p.identity).join(',');
    },
    async leave() {
      this.unwatch();
      if (this._share) { this._share.st.getTracks().forEach((t) => t.stop()); this._share = null; }
      this._watchers.clear();
      if (room) { const r = room; room = null; await r.disconnect(); }
      this._cutAt = 0; this._session(false);
    },
    who() {
      if (!room) return '';
      const names = [room.localParticipant.name || 'eu'];
      room.remoteParticipants.forEach((p) => names.push(p.name || p.identity));
      return names.join(', ');
    },
  };
  document.addEventListener('visibilitychange', () => { const v = window.NovinhoVoice; if (v.visible()) v._micBack(); });
  // Ajudas da interface: imagens com login (cache), escolher e enviar arquivo, teclado do celular, rolagem.
  const blobs = new Map();
  window.NovinhoUI = {
    async blobUrl(url, token, ver) {
      const k = url + '#' + ver;
      if (blobs.has(k)) return blobs.get(k);
      let out = '';
      try {
        const r = await fetch(url, { headers: { Authorization: 'Bearer ' + token } });
        if (r.ok) out = URL.createObjectURL(await r.blob());
      } catch (e) {}
      blobs.set(k, out);
      return out;
    },
    // abre o seletor, envia o arquivo por PUT; devolve "" (ok), "cancel" ou a mensagem de erro
    pickAndPut(url, token, accept) {
      return new Promise((ok) => {
        const i = document.createElement('input');
        i.type = 'file'; i.accept = accept;
        i.onchange = async () => {
          const f = i.files && i.files[0];
          if (!f) return ok('cancel');
          try {
            const r = await fetch(url, { method: 'PUT', headers: { Authorization: 'Bearer ' + token }, body: f });
            if (r.ok) return ok('');
            let m = 'erro ' + r.status; try { m = (await r.json()).error || m; } catch (e) {}
            ok(m);
          } catch (e) { ok('sem conexão'); }
        };
        i.oncancel = () => ok('cancel');
        i.click();
      });
    },
    // escolhe uma imagem para recortar: "cancel" | "ok|w|h|src" | "gif|w|h|src" (o recorte é feito quadro a quadro) | "err|mensagem"
    pickForCrop(accept) {
      return new Promise((ok) => {
        const i = document.createElement('input');
        i.type = 'file'; i.accept = accept;
        i.onchange = () => {
          const f = i.files && i.files[0];
          if (!f) return ok('cancel');
          this._cropFile = f;
          const kind = f.type === 'image/gif' ? 'gif|' : 'ok|';
          const isSvg = f.type === 'image/svg+xml' || /\.svg$/i.test(f.name);
          const load = (blob) => {
          const src = URL.createObjectURL(blob);
          const im = new Image();
          im.onload = () => { this._cropImg = im; ok(kind + (im.naturalWidth || 512) + '|' + (im.naturalHeight || 512) + '|' + src); };
          im.onerror = () => ok('err|Não consegui abrir essa imagem.');
          im.src = src;
          };
          if (!isSvg) return load(f);
          // SVG: tira scripts, eventos, links e foreignObject antes de desenhar (senão o navegador bloqueia o recorte)
          f.text().then((t) => {
            const d = new DOMParser().parseFromString(t, 'image/svg+xml');
            if (d.querySelector('parsererror')) return ok('err|Não consegui ler esse SVG.');
            d.querySelectorAll('script,foreignObject,image,use,iframe,a').forEach((n) => n.remove());
            d.querySelectorAll('*').forEach((n) => [...n.attributes].forEach((at) => { if (/^on/i.test(at.name) || /href$/i.test(at.name)) n.removeAttribute(at.name); }));
            const svg = d.documentElement;
            if (!svg.getAttribute('width') && svg.getAttribute('viewBox')) { const v = svg.getAttribute('viewBox').split(/[\s,]+/); svg.setAttribute('width', v[2]); svg.setAttribute('height', v[3]); }
            load(new Blob([new XMLSerializer().serializeToString(d)], { type: 'image/svg+xml' }));
          }).catch(() => ok('err|Não consegui ler esse SVG.'));
        };
        i.oncancel = () => ok('cancel');
        i.click();
      });
    },
    // conteúdo do arquivo escolhido (GIF)
    async pickedBytes() { return new Uint8Array(this._cropFile ? await this._cropFile.arrayBuffer() : 0); },
    // envia uma imagem já pronta; "" ok ou erro
    async putBytes(url, token, bytes) {
      try {
        const r = await fetch(url, { method: 'PUT', headers: { Authorization: 'Bearer ' + token }, body: bytes });
        if (r.ok) return '';
        let m = 'erro ' + r.status; try { m = (await r.json()).error || m; } catch (e) {}
        return m;
      } catch (e) { return 'sem conexão'; }
    },
    // recorta (sx,sy,sw,sh da imagem original) para ow x oh e envia; "" ok ou erro
    async cropPut(url, token, sx, sy, sw, sh, ow, oh, jpeg) {
      const im = this._cropImg;
      if (!im) return 'imagem não carregada';
      const cv = document.createElement('canvas');
      cv.width = ow; cv.height = oh;
      const g = cv.getContext('2d');
      g.imageSmoothingQuality = 'high';
      g.drawImage(im, sx, sy, sw, sh, 0, 0, ow, oh);
      let blob = null;
      // com partes transparentes, o JPEG deixaria o fundo preto
      if (jpeg) { const d = g.getImageData(0, 0, ow, oh).data; for (let i = 3; i < d.length; i += 4) if (d[i] < 255) { jpeg = false; break; } }
      try { blob = await new Promise((r) => cv.toBlob(r, jpeg ? 'image/jpeg' : 'image/png', 0.9)); } catch (e) { return 'não consegui preparar a imagem'; }
      if (!blob) return 'não consegui preparar a imagem';
      try {
        const r = await fetch(url, { method: 'PUT', headers: { Authorization: 'Bearer ' + token }, body: blob });
        if (r.ok) return '';
        let m = 'erro ' + r.status; try { m = (await r.json()).error || m; } catch (e) {}
        return m;
      } catch (e) { return 'sem conexão'; }
    },
    cropDone() { if (this._cropImg) { URL.revokeObjectURL(this._cropImg.src); } this._cropImg = null; this._cropFile = null; },
    // escolhe um arquivo (câmera/galeria/arquivos) e envia como anexo da conversa; "" ok, "cancel" ou erro
    pickAndSend(base, cid, token, content) {
      return new Promise((ok) => {
        const i = document.createElement('input');
        i.type = 'file';
        i.onchange = async () => {
          const f = i.files && i.files[0];
          if (!f) return ok('cancel');
          try {
            const meta = new TextEncoder().encode(JSON.stringify({ name: f.name, content }));
            const head = new Uint8Array(4); new DataView(head.buffer).setUint32(0, meta.length, true);
            const body = new Blob([head, meta, f]);
            const r = await fetch(base + '/channels/' + cid + '/attachments', { method: 'POST', headers: { Authorization: 'Bearer ' + token }, body });
            if (r.ok) return ok('');
            let m = 'erro ' + r.status; try { m = (await r.json()).error || m; } catch (e) {}
            ok(m);
          } catch (e) { ok('sem conexão'); }
        };
        i.oncancel = () => ok('cancel');
        i.click();
      });
    },
    async download(url, token, name) {
      const r = await fetch(url, { headers: { Authorization: 'Bearer ' + token } });
      const u = URL.createObjectURL(await r.blob());
      const a = document.createElement('a'); a.href = u; a.download = name; document.body.appendChild(a); a.click(); a.remove();
      setTimeout(() => URL.revokeObjectURL(u), 10000);
    },
    focus(id) { setTimeout(() => { const e = document.getElementById(id); if (e) e.focus(); }, 30); },
    // envolve o trecho selecionado (ou o cursor) com ** * __ e avisa o app
    wrapSel(id, mark) {
      const e = document.getElementById(id); if (!e) return;
      const a = e.selectionStart ?? e.value.length, b = e.selectionEnd ?? a;
      const v = e.value;
      e.value = v.slice(0, a) + mark + v.slice(a, b) + mark + v.slice(b);
      e.dispatchEvent(new Event('input', { bubbles: true }));
      e.focus(); const pos = a === b ? a + mark.length : b + mark.length * 2; e.setSelectionRange(pos, pos);
    },
    copy(t) { try { navigator.clipboard.writeText(t); } catch (e) {} },
    // prints da aba Melhorias: guardados aqui até o pedido existir; depois vão por POST ?name=
    _pend: [],
    _pid: 0,
    _addPend(files) {
      for (const f of files) { if (!f || !/^image\//.test(f.type)) continue; this._pend.push({ id: ++this._pid, f, url: URL.createObjectURL(f) }); }
      return this.pendList();
    },
    pendList() { return JSON.stringify(this._pend.map((p) => [p.id, p.url])); },
    pickPending() {
      return new Promise((ok) => {
        const i = document.createElement('input'); i.type = 'file'; i.accept = 'image/*'; i.multiple = true;
        i.onchange = () => ok(this._addPend([...(i.files || [])]));
        i.oncancel = () => ok(this.pendList());
        i.click();
      });
    },
    // imagens da área de transferência: o Chrome/Edge do Windows às vezes só entrega o print em "items"
    _clipImgs(ev) {
      const d = ev.clipboardData; if (!d) return [];
      let fs = [...(d.files || [])].filter((f) => /^image\//.test(f.type));
      if (!fs.length) fs = [...(d.items || [])].filter((i) => i.kind === 'file' && /^image\//.test(i.type)).map((i) => i.getAsFile()).filter(Boolean);
      return fs;
    },
    pastePending(ev) {
      const fs = this._clipImgs(ev);
      if (!fs.length) return false;
      ev.preventDefault(); this._addPend(fs); return true;
    },
    dropPending(id) { const i = this._pend.findIndex((p) => p.id === id); if (i >= 0) { URL.revokeObjectURL(this._pend[i].url); this._pend.splice(i, 1); } },
    async _post(url, token, f) {
      const name = f.name && f.name !== 'image.png' ? f.name : 'print-' + Date.now() + '.png';
      const r = await fetch(url + '?name=' + encodeURIComponent(name), { method: 'POST', headers: { Authorization: 'Bearer ' + token, 'Content-Type': 'application/octet-stream' }, body: f });
      if (r.ok) return '';
      let m = 'erro ' + r.status; try { m = (await r.json()).error || m; } catch (e) {} return m;
    },
    async uploadPending(url, token) {
      const all = this._pend.splice(0);
      for (const p of all) { try { const e = await this._post(url, token, p.f); if (e) return e; } catch (e) { return 'sem conexão'; } URL.revokeObjectURL(p.url); }
      return '';
    },
    pickAndPost(url, token) {
      return new Promise((ok) => {
        const i = document.createElement('input'); i.type = 'file'; i.accept = 'image/*'; i.multiple = true;
        i.onchange = async () => {
          const fs = [...(i.files || [])]; if (!fs.length) return ok('cancel');
          for (const f of fs) { try { const e = await this._post(url, token, f); if (e) return ok(e); } catch (e) { return ok('sem conexão'); } }
          ok('');
        };
        i.oncancel = () => ok('cancel');
        i.click();
      });
    },
    // separa o print na hora do Ctrl+V (depois do evento o navegador esvazia a área de transferência)
    grabClip(ev) { const fs = this._clipImgs(ev); if (fs.length) ev.preventDefault(); this._grab = fs; return fs.length; },
    async postGrabbed(url, token) {
      const fs = this._grab || []; this._grab = [];
      for (const f of fs) { try { const e = await this._post(url, token, f); if (e) return e; } catch (e) { return 'sem conexão'; } }
      return '';
    },
    async pasteAndPost(ev, url, token) {
      const fs = this._clipImgs(ev);
      if (!fs.length) return 'none';
      ev.preventDefault();
      for (const f of fs) { try { const e = await this._post(url, token, f); if (e) return e; } catch (e) { return 'sem conexão'; } }
      return '';
    },
    pref(k, d) { const v = localStorage.getItem('pref_' + k); return v === null ? d : v; },
    setPref(k, v) { localStorage.setItem('pref_' + k, v); },
    async askNotify() { try { return await Notification.requestPermission(); } catch (e) { return 'denied'; } },
    notifyState() { return window.Notification ? Notification.permission : 'unsupported'; },
    // aviso de mensagem com a aba aberta (só com a permissão do navegador); som curto opcional
    notify(title, body, mention) {
      const P = this.pref;
      if (P('n_mentions', '0') === '1' && !mention) return;
      if (P('n_sound', '1') === '1') {
        try { const a = new (window.AudioContext || window.webkitAudioContext)(); const o = a.createOscillator(), g = a.createGain();
          o.frequency.value = mention ? 880 : 660; g.gain.value = 0.08; o.connect(g); g.connect(a.destination); o.start(); o.stop(a.currentTime + 0.15);
          // fecha sempre: som aberto que sobra segue ligado durante a call
          setTimeout(() => a.close().catch(() => {}), 600); } catch (e) {}
      }
      if (P('n_popup', '1') === '1' && window.Notification && Notification.permission === 'granted') {
        try { new Notification(title, { body: P('n_preview', '1') === '1' ? body : 'Nova mensagem', tag: 'novinho' }); } catch (e) {}
      }
    },
    async devices() {
      try {
        let l = await navigator.mediaDevices.enumerateDevices();
        if (l.some((d) => d.kind === 'audioinput' && !d.label)) {
          const st = await navigator.mediaDevices.getUserMedia({ audio: true }); st.getTracks().forEach((t) => t.stop());
          l = await navigator.mediaDevices.enumerateDevices();
        }
        if (l.some((d) => d.kind === 'videoinput' && !d.label)) {
          try { const st = await navigator.mediaDevices.getUserMedia({ video: true }); st.getTracks().forEach((t) => t.stop()); } catch (e) {}
          l = await navigator.mediaDevices.enumerateDevices();
        }
        return JSON.stringify(l.filter((d) => d.deviceId && d.deviceId !== 'default' && d.deviceId !== 'communications').map((d) => ({ k: d.kind, id: d.deviceId, l: d.label || d.kind })));
      } catch (e) { return '[]'; }
    },
    // teste do microfone: nível de 0 a 1 enquanto a tela de Voz e vídeo estiver aberta
    async micTest(on) {
      const t = this._test;
      if (t) { t.st.getTracks().forEach((x) => x.stop()); t.ctx.close(); this._test = null; }
      if (!on) return true;
      try {
        const o = window.NovinhoVoice.micOpts();
        const st = await navigator.mediaDevices.getUserMedia({ audio: o.deviceId ? { ...o, deviceId: { exact: o.deviceId } } : o });
        const ctx = new (window.AudioContext || window.webkitAudioContext)();
        const an = ctx.createAnalyser(); an.fftSize = 512; ctx.createMediaStreamSource(st).connect(an);
        this._test = { st, ctx, an, buf: new Uint8Array(an.fftSize) };
        return true;
      } catch (e) { return false; }
    },
    micLevel() {
      const t = this._test; if (!t) return 0;
      t.an.getByteTimeDomainData(t.buf);
      let m = 0; for (const v of t.buf) m = Math.max(m, Math.abs(v - 128));
      return Math.min(1, m / 64);
    },
    // prévia da câmera num elemento (id); off = desliga
    async camPreview(id, on) {
      if (this._cam) { this._cam.getTracks().forEach((x) => x.stop()); this._cam = null; }
      const el = document.getElementById(id); if (el) el.innerHTML = '';
      if (!on || !el) return true;
      try {
        const d = this.pref('cam', '');
        const st = await navigator.mediaDevices.getUserMedia({ video: d ? { deviceId: { exact: d } } : true });
        this._cam = st; const v = document.createElement('video'); v.autoplay = true; v.muted = true; v.playsInline = true; v.srcObject = st; el.appendChild(v);
        return true;
      } catch (e) { return false; }
    },
    now() { return Date.now(); },
    hm(ms, h24) { return new Date(ms).toLocaleTimeString('pt-BR', { hour: '2-digit', minute: '2-digit', hour12: !h24 }); },
    date(ms) { return new Date(ms).toLocaleDateString('pt-BR', { day: 'numeric', month: 'long', year: 'numeric' }); },
    bottom(id) { const go = () => { const e = document.getElementById(id); if (e) e.scrollTop = e.scrollHeight; }; go(); requestAnimationFrame(go); setTimeout(go, 120); setTimeout(go, 500); },
    copy(t) { return navigator.clipboard ? navigator.clipboard.writeText(t).then(() => true, () => false) : Promise.resolve(false); },
    dayName(ms) {
      const d = new Date(ms), n = new Date(), day = (x) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
      const k = Math.round((day(n) - day(d)) / 864e5);
      if (k === 0) return 'Hoje';
      if (k === 1) return 'Ontem';
      return d.toLocaleDateString('pt-BR', d.getFullYear() === n.getFullYear() ? { day: 'numeric', month: 'long' } : { day: 'numeric', month: 'long', year: 'numeric' });
    },
    shortWhen(ms, h24) {
      const k = this.dayName(ms);
      if (k === 'Hoje') return this.hm(ms, h24);
      return k === 'Ontem' ? 'ontem' : new Date(ms).toLocaleDateString('pt-BR', { day: '2-digit', month: '2-digit' });
    },
    // call inteira em tela cheia (no iPhone, que não deixa, não faz nada)
    async fullCall() {
      const e = document.getElementById('call');
      if (document.fullscreenElement) return document.exitFullscreen().catch(() => {});
      if (e && e.requestFullscreen) await e.requestFullscreen().catch(() => {});
    },
    // aparência da conta (mesmas contas de cor do app de PC: theme.slint)
    theme(txt) {
      const l = this._look = JSON.parse(txt), d = document.documentElement, st = d.style;
      const mq = this._mq || (this._mq = window.matchMedia('(prefers-color-scheme: light)'));
      if (!mq._nov) { mq._nov = true; mq.addEventListener('change', () => { if (this._look && this._look.theme === 2) this.theme(JSON.stringify(this._look)); }); }
      const dark = l.theme === 2 ? !mq.matches : l.theme !== 1;
      const rgb = (h) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16));
      const hex = (c) => '#' + c.map((v) => Math.round(Math.max(0, Math.min(255, v))).toString(16).padStart(2, '0')).join('');
      const mix = (a, b, k) => hex(rgb(a).map((v, i) => v * k + rgb(b)[i] * (1 - k)));
      const bg = dark
        ? { bg: '#0e0f13', panel: '#17181d', panel2: '#1a1c22', hover: '#23252d', active: '#2a2d36', footer: '#1c1e24', line: '#262830', pb: '#1f2128', wnav: '#111217', wbody: '#131419', mbox: '#15161b' }
        : { bg: '#e9eaee', panel: '#f6f7f9', panel2: '#ffffff', hover: '#eceef1', active: '#dfe2e7', footer: '#ffffff', line: '#e1e3e8', pb: '#e4e6ea', wnav: '#f0f1f4', wbody: '#f6f7f9', mbox: '#f6f7f9' };
      const tinge = [null, '#1e2a78', '#14663a', '#b02668'][l.preset];
      for (const k in bg) st.setProperty('--' + k, tinge ? mix(bg[k], tinge, dark ? 0.84 : 0.93) : bg[k]);
      // cor principal e o degradê dos botões (a outra ponta: a secundária ou a principal mais escura)
      const a = l.accent, c = rgb(a), def = a === '#f5b324' && !l.accent2;
      const mx = Math.max(...c), mn = Math.min(...c), D = mx - mn;
      const hue = !D ? 0 : ((mx === c[0] ? (c[1] - c[2]) / D : mx === c[1] ? (c[2] - c[0]) / D + 2 : (c[0] - c[1]) / D + 4) * 60 + 360) % 360;
      st.setProperty('--accent', a);
      st.setProperty('--g1', def ? '#ffc94a' : a);
      st.setProperty('--g2', def ? '#e39a0b' : l.accent2 || hex(c.map((v) => v * 0.86)));
      st.setProperty('--ink', mx / 255 > 0.72 && hue > 30 && hue < 200 ? '#1b1200' : '#ffffff');
      st.setProperty('--fs', l.font);
      st.setProperty('--k', [0.25, 1, 1.6][l.corners]);
      st.setProperty('--dd', l.density - 1);
      d.dataset.theme = dark ? 'dark' : 'light';
      const m = document.querySelector('meta[name=theme-color]'); if (m) m.content = getComputedStyle(d).getPropertyValue('--bg').trim();
    },
  };
  // Parte visível da tela com o teclado aberto. O iPhone encolhe a área visível e também a desliza
  // para baixo (offsetTop): o app acompanha os dois, senão a tela sobe e sobra um vão até o teclado.
  const vv = window.visualViewport;
  let keys = false;
  const setVV = () => {
    const d = document.documentElement;
    if (vv && vv.scale > 1.01) return; // zoom com os dedos: não mexe no tamanho
    const h = vv ? vv.height : window.innerHeight;
    const open = !!vv && d.clientHeight - h > 60;
    // conversa que estava no fim continua no fim: as últimas mensagens ficam acima do teclado
    const m = document.getElementById('msgs'), end = !!m && m.scrollHeight - m.scrollTop - m.clientHeight < 60;
    d.style.setProperty('--vvh', h + 'px');
    // sem teclado o deslocamento é zero (há iPhone que esquece um resto ao fechar)
    d.style.setProperty('--vvt', (open ? vv.offsetTop : 0) + 'px');
    d.classList.toggle('kb', open);
    if (end) m.scrollTop = m.scrollHeight;
    if (open && !keys) showField();
    keys = open;
  };
  // ao tocar na caixa de mensagem aparece a barra de negrito/itálico: a conversa que estava no fim sobe junto
  document.addEventListener('focusin', (e) => {
    const m = document.getElementById('msgs');
    if (m && e.target.closest('.comp') && m.scrollHeight - m.scrollTop - m.clientHeight < 110) m.scrollTop = m.scrollHeight;
  });
  // deixa o campo em uso inteiro à vista dentro da área que rola
  const showField = () => requestAnimationFrame(() => {
    const e = document.activeElement;
    if (!e || !e.matches('input,textarea')) return;
    const box = e.closest('.wc,.bdy,.auth,.scr,.modal');
    if (!box) return;
    const f = (e.closest('.in,.fld,.code,.ta') || e).getBoundingClientRect(), b = box.getBoundingClientRect();
    if (f.top < b.top + 8) box.scrollTop -= b.top + 8 - f.top;
    else if (f.bottom > b.bottom - 8) box.scrollTop += Math.min(f.bottom - b.bottom + 8, f.top - b.top - 8);
  });
  document.addEventListener('focusin', () => { if (keys) showField(); });
  setVV();
  if (vv) { vv.addEventListener('resize', setVV); vv.addEventListener('scroll', setVV); }
  window.addEventListener('resize', setVV);

  // Chave de segurança / PIN / biometria do aparelho (WebAuthn). Tudo em base64url, como o servidor espera.
  const b64 = (buf) => btoa(String.fromCharCode(...new Uint8Array(buf))).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
  const unb64 = (s) => Uint8Array.from(atob(s.replace(/-/g, '+').replace(/_/g, '/')), (c) => c.charCodeAt(0));
  window.NovinhoAuth = {
    available() { return !!(window.PublicKeyCredential && navigator.credentials); },
    async passkeyCreate(challenge, rpId, userId, userName, credIds) {
      const cred = await navigator.credentials.create({
        publicKey: {
          challenge: unb64(challenge),
          rp: { id: rpId, name: 'Novinho' },
          user: { id: unb64(userId), name: userName, displayName: userName },
          pubKeyCredParams: [{ type: 'public-key', alg: -7 }, { type: 'public-key', alg: -257 }],
          excludeCredentials: credIds.map((id) => ({ type: 'public-key', id: unb64(id) })),
          authenticatorSelection: { residentKey: 'preferred', userVerification: 'required' },
          timeout: 120000,
        },
      });
      return JSON.stringify({ client_data_json: b64(cred.response.clientDataJSON), attestation_object: b64(cred.response.attestationObject) });
    },
    async passkeyGet(challenge, rpId, credIds) {
      const cred = await navigator.credentials.get({
        publicKey: {
          challenge: unb64(challenge),
          rpId,
          allowCredentials: credIds.map((id) => ({ type: 'public-key', id: unb64(id) })),
          userVerification: 'required',
          timeout: 120000,
        },
      });
      const r = cred.response;
      return JSON.stringify({
        credential_id: b64(cred.rawId),
        client_data_json: b64(r.clientDataJSON),
        authenticator_data: b64(r.authenticatorData),
        signature: b64(r.signature),
      });
    },
  };
})();
