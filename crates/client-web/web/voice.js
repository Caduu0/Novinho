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
        if (track.kind === 'audio') { const a = track.attach(); a.muted = !!self._deaf; sink().appendChild(a); }
      });
      room.on(L.RoomEvent.TrackUnsubscribed, (track) => track.detach().forEach((e) => e.remove()));
      await room.connect(url, token);
      const P = window.NovinhoUI.pref, mic = P('mic', ''), out = P('out', '');
      if (out) { try { await room.switchActiveDevice('audiooutput', out); } catch (e) {} }
      if (withMic) await room.localParticipant.setMicrophoneEnabled(true, mic ? { deviceId: mic } : undefined);
    },
    async mute(m) { if (room) await room.localParticipant.setMicrophoneEnabled(!m); },
    deaf(d) { this._deaf = d; sink().querySelectorAll('audio').forEach((a) => { a.muted = d; }); },
    async camera(on) { if (room) await room.localParticipant.setCameraEnabled(on); },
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
        return JSON.stringify(l.filter((d) => d.kind === 'audioinput' || d.kind === 'audiooutput').map((d) => ({ k: d.kind, id: d.deviceId, l: d.label || d.kind })));
      } catch (e) { return '[]'; }
    },
    now() { return Date.now(); },
    hm(ms, h24) { return new Date(ms).toLocaleTimeString('pt-BR', { hour: '2-digit', minute: '2-digit', hour12: !h24 }); },
    date(ms) { return new Date(ms).toLocaleDateString('pt-BR', { day: 'numeric', month: 'long', year: 'numeric' }); },
    bottom(id) { const e = document.getElementById(id); if (e) e.scrollTop = e.scrollHeight; },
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
  // altura real da tela com o teclado aberto (o app encolhe e o campo de mensagem sobe junto)
  const vv = window.visualViewport;
  const setVV = () => document.documentElement.style.setProperty('--vvh', (vv ? vv.height : window.innerHeight) + 'px');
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
