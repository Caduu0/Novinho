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
        if (track.kind === 'audio') sink().appendChild(track.attach());
      });
      room.on(L.RoomEvent.TrackUnsubscribed, (track) => track.detach().forEach((e) => e.remove()));
      await room.connect(url, token);
      if (withMic) await room.localParticipant.setMicrophoneEnabled(true);
    },
    async mute(m) { if (room) await room.localParticipant.setMicrophoneEnabled(!m); },
    async leave() { if (room) { const r = room; room = null; await r.disconnect(); } },
    who() {
      if (!room) return '';
      const names = [room.localParticipant.name || 'eu'];
      room.remoteParticipants.forEach((p) => names.push(p.name || p.identity));
      return names.join(', ');
    },
  };
  // Chave de segurança / PIN / biometria do aparelho (WebAuthn). Tudo em base64url, como o servidor espera.
  const b64 = (buf) => btoa(String.fromCharCode(...new Uint8Array(buf))).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
  const unb64 = (s) => Uint8Array.from(atob(s.replace(/-/g, '+').replace(/_/g, '/')), (c) => c.charCodeAt(0));
  window.NovinhoAuth = {
    available() { return !!(window.PublicKeyCredential && navigator.credentials); },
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
