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
      room = new L.Room({ adaptiveStream: true, dynacast: true });
      room.on(L.RoomEvent.TrackSubscribed, (track) => {
        const self = window.NovinhoVoice;
        if (track.kind === 'audio') { const a = track.attach(); a.muted = !!self._deaf; a.volume = self._vol ?? Number(window.NovinhoUI.pref('outvol', '100')) / 100; sink().appendChild(a); }
      });
      room.on(L.RoomEvent.TrackUnsubscribed, (track) => track.detach().forEach((e) => e.remove()));
      await room.connect(url, token);
      const P = window.NovinhoUI.pref, out = P('out', '');
      if (out) { try { await room.switchActiveDevice('audiooutput', out); } catch (e) {} }
      if (withMic) await room.localParticipant.setMicrophoneEnabled(true, this.micOpts());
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
    setVolume(v) { this._vol = v; sink().querySelectorAll('audio').forEach((a) => { a.volume = v; }); },
    inCall() { return !!room; },
    async mute(m) { if (room) await room.localParticipant.setMicrophoneEnabled(!m, m ? undefined : this.micOpts()); },
    deaf(d) { this._deaf = d; sink().querySelectorAll('audio').forEach((a) => { a.muted = d; }); },
    async camera(on) { const c = window.NovinhoUI.pref('cam', ''); if (room) await room.localParticipant.setCameraEnabled(on, on && c ? { deviceId: c } : undefined); },
    async screen(on) { if (room) await room.localParticipant.setScreenShareEnabled(on); },
    // quem está falando agora (ids separados por vírgula); também encaixa os vídeos nos quadrinhos da grade
    speaking() {
      if (!room) return '';
      const L = window.LivekitClient;
      const ps = [room.localParticipant, ...room.remoteParticipants.values()];
      ps.forEach((p) => {
        const el = document.getElementById('vid-' + p.identity);
        if (!el) return;
        const pub = p.getTrackPublication(L.Track.Source.ScreenShare) || p.getTrackPublication(L.Track.Source.Camera);
        const tr = pub && pub.track && !pub.isMuted ? pub.track : null;
        const has = el.firstChild;
        if (tr && !has) el.appendChild(tr.attach());
        if (!tr && has) { el.innerHTML = ''; }
      });
      return ps.filter((p) => p.isSpeaking).map((p) => p.identity).join(',');
    },
    async leave() { if (room) { const r = room; room = null; await r.disconnect(); } },
    who() {
      if (!room) return '';
      const names = [room.localParticipant.name || 'eu'];
      room.remoteParticipants.forEach((p) => names.push(p.name || p.identity));
      return names.join(', ');
    },
  };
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
          o.frequency.value = mention ? 880 : 660; g.gain.value = 0.08; o.connect(g); g.connect(a.destination); o.start(); o.stop(a.currentTime + 0.15); } catch (e) {}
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
    theme(mode, accent, scale, round) {
      const d = document.documentElement;
      const dark = mode === 'auto' ? !window.matchMedia('(prefers-color-scheme: light)').matches : mode !== 'light';
      d.dataset.theme = dark ? 'dark' : 'light';
      d.style.setProperty('--accent', accent);
      d.style.setProperty('--scale', scale);
      d.dataset.round = round ? '1' : '0';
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
    d.style.setProperty('--vvh', h + 'px');
    // sem teclado o deslocamento é zero (há iPhone que esquece um resto ao fechar)
    d.style.setProperty('--vvt', (open ? vv.offsetTop : 0) + 'px');
    if (open && !keys) showField();
    keys = open;
  };
  // deixa o campo em uso inteiro à vista dentro da área que rola
  const showField = () => requestAnimationFrame(() => {
    const e = document.activeElement;
    if (!e || !e.matches('input,textarea')) return;
    const box = e.closest('.scroll,.modal');
    if (!box) return;
    const f = (e.closest('.field') || e).getBoundingClientRect(), b = box.getBoundingClientRect();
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
