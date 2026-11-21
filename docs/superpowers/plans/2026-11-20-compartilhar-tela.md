# Compartilhar tela Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Quem está numa call transmite uma janela ou monitor (720p/1080p × 15/30/60 fps, padrão 720p30) e os outros assistem dentro do app.

**Architecture:** `novinho-client-voice` ganha captura (libwebrtc `DesktopCapturer` → I420 → `NativeVideoSource` → faixa LiveKit com origem `Screenshare`) e recepção (`NativeVideoStream` → RGBA no quadro mais recente). `novinho-client-ui` ganha o modal de escolha, o botão no rodapé da call, a etiqueta AO VIVO e o painel do espectador. Servidor e protocolo não mudam (o token já permite publicar).

**Tech Stack:** Rust, `livekit` 0.12 / `libwebrtc` 0.4.2 (`desktop_capturer`, `native::video_source`, `video_stream`, `yuv_helper`), Slint 1.19 (renderer software), LiveKit local em Docker (`novinho-test-lk`, chaves `devkey`/`secret`).

**Spec:** `docs/superpowers/specs/2026-11-20-compartilhar-tela-design.md`

## Global Constraints

- Padrão do modal: aba **Janelas**, já com uma janela escolhida (a primeira que não seja o próprio Novinho), resolução **720p**, **30 fps**. Sem rótulo "padrão".
- Resolução: 720p = 1280×720, 1080p = 1920×1080 (mantém proporção; nunca amplia acima da fonte). FPS: 15, 30 ou 60, independentes da resolução.
- Taxas de bits máximas (bps): 720p → 1_500_000 / 2_500_000 / 4_000_000 para 15/30/60 fps; 1080p → 2_500_000 / 4_500_000 / 7_000_000.
- Espectador assiste a uma transmissão por vez e só baixa vídeo ao clicar em Assistir (faixas `Screenshare` começam sem assinatura).
- Guardar só o quadro mais recente por espectador (nunca fila).
- Textos da interface em português; commits na identidade do usuário, **sem Co-Authored-By**.
- Compilar com `$env:Path += ";$env:USERPROFILE\.cargo\bin"`; encerrar `novinho`/`novinho-server` antes de recompilar.

## Review Focus

- Fonte sumiu (janela fechada) ou capturador falha no meio da transmissão: parar, avisar com toast e voltar o botão a "Transmitir".
- Sair da call, trocar de canal ou perder conexão com transmissão ativa: transmissão encerra e o estado da UI limpa.
- Dois transmitindo ao mesmo tempo, espectador troca de um para o outro: nenhum vazamento de assinatura e sem quadro do anterior.
- Transmissor para enquanto alguém assiste: painel do espectador fecha e volta ao chat.
- Janela minimizada ou com título vazio na lista; monitor único (aba Telas com 1 item); lista vazia (modal não pode abrir "quebrado").

---

### Task 1: Presets e listagem de fontes (client-voice)

**Files:**
- Create: `crates/client-voice/src/screen.rs`
- Modify: `crates/client-voice/src/lib.rs` (`pub mod screen;`)
- Test: no próprio `screen.rs` (`#[cfg(test)]`)

**Interfaces:**
- Produces:
  - `pub enum Res { P720, P1080 }`
  - `pub struct ShareQuality { pub res: Res, pub fps: u32 }` com `impl Default` (720p, 30) e `pub fn validate(self) -> Result<Self, String>` (fps ∈ {15,30,60})
  - `pub fn target_size(q: ShareQuality, src_w: u32, src_h: u32) -> (u32, u32)` (cabe em 1280×720 ou 1920×1080, mantém proporção, dimensões pares, nunca maior que a fonte)
  - `pub fn max_bitrate(q: ShareQuality) -> u64`
  - `pub struct SourceInfo { pub id: u64, pub title: String, pub monitor: bool }`
  - `pub fn list_sources() -> (Vec<SourceInfo>, Vec<SourceInfo>)` (janelas, monitores), janelas sem título vazio e sem a janela "Novinho"

- [ ] **Step 1: Write the failing tests** em `screen.rs`: `default_is_720p30`, `rejects_bad_fps` (fps 24 → Err), `bitrate_table` (os 6 valores da seção Global Constraints), `target_size_keeps_ratio_and_even` (1920×1080→P720 = (1280,720); 3440×1440→P1080 = (1920,800); 800×600→P1080 = (800,600) sem ampliar; 1366×769→P720 par).
- [ ] **Step 2: Run** `cargo test -p novinho-client-voice screen` — Expected: FAIL (módulo não existe).
- [ ] **Step 3: Implement** as funções acima; `list_sources` cria `DesktopCapturer::new(DesktopCapturerOptions::new(DesktopCaptureSourceType::Window))` e depois `Screen`, usando `get_source_list()` (`id()`, `title()`); devolve vazio se `new` der `None`.
- [ ] **Step 4: Run** o mesmo comando — Expected: PASS.
- [ ] **Step 5: Commit** `feat(voice): presets de qualidade e lista de janelas/telas`.

### Task 2: Publicar a tela (client-voice)

**Files:**
- Modify: `crates/client-voice/src/lib.rs` (comandos, eventos, `Session.share`)
- Create: `crates/client-voice/src/capture.rs`

**Interfaces:**
- Consumes: Task 1 (`ShareQuality`, `target_size`, `max_bitrate`, `SourceInfo`).
- Produces:
  - `VoiceCmd::StartShare { source_id: u64, monitor: bool, quality: ShareQuality }` e `VoiceCmd::StopShare`
  - `VoiceEvent::ShareStarted` e `VoiceEvent::ShareStopped(Option<String>)` (motivo quando não foi pedido pelo usuário)
  - `capture::Capture::start(source_id, monitor, quality, src: NativeVideoSource, on_end: impl FnOnce(String) + Send + 'static) -> Result<Capture, String>` e `Capture::stop(self)`

- [ ] **Step 1: Implement `capture.rs`:** thread própria; cria `DesktopCapturer` do tipo certo com cursor, `start_capture(Some(fonte com o id), cb)`; laço chama `capture_frame()` a cada `1/fps` s (corrige a deriva medindo o tempo); no callback converte o `DesktopFrame` (BGRA, usar `yuv_helper::argb_to_i420` — a ordem de bytes BGRA little-endian corresponde a ARGB do libyuv), escala com `I420Buffer::scale(w,h)` quando `target_size` for diferente do original e chama `source.capture_frame(&VideoFrame::new(VideoRotation::VideoRotation0, buf))`. Erro do capturador ou fonte inválida chama `on_end("a janela transmitida foi fechada")`.
- [ ] **Step 2: Implement em `lib.rs`:** `StartShare` cria `NativeVideoSource::new(VideoResolution{width,height}, true)` com o tamanho de `target_size` da fonte (obtido do primeiro quadro; se ainda desconhecido, usar 1280×720 e `Capture` recria a fonte), `LocalVideoTrack::create_video_track("tela", RtcVideoSource::Native(src))`, publica com `TrackPublishOptions { source: TrackSource::Screenshare, video_encoding: Some(VideoEncoding { max_bitrate: max_bitrate(q), max_framerate: q.fps as f64 }), simulcast: false, ..Default::default() }`, emite `ShareStarted`. `StopShare`, sair da call e `on_end` despublicam (`unpublish_track`), param `Capture` e emitem `ShareStopped`.
- [ ] **Step 3: Verify (compila):** `cargo build -p novinho-client-voice` — Expected: sucesso, sem avisos novos.
- [ ] **Step 4: Commit** `feat(voice): transmitir janela ou tela pelo LiveKit`.

### Task 3: Assistir (client-voice) e teste ponta a ponta

**Files:**
- Modify: `crates/client-voice/src/lib.rs`
- Create: `crates/client-voice/src/viewer.rs`, `crates/client-voice/examples/share_test.rs`

**Interfaces:**
- Consumes: Task 2.
- Produces:
  - `Peer` ganha `pub sharing: bool`
  - `VoiceCmd::Watch(String)` (id do participante) e `VoiceCmd::Unwatch`
  - `VoiceEvent::Watching { peer: String, ok: bool }`
  - `pub struct VideoFrameRgba { pub width: u32, pub height: u32, pub data: Vec<u8> }` e `pub fn take_frame() -> Option<VideoFrameRgba>` (global, guarda só o último quadro; devolve e esvazia)
  - `VoiceEvent::FrameReady` (enviado no máximo uma vez enquanto o quadro anterior não foi lido)

- [ ] **Step 1: Escrever `examples/share_test.rs`** (falha primeiro por falta de API): entra em `ws://127.0.0.1:7880` com dois tokens `devkey/secret` gerados no próprio exemplo (JWT HS256, sala `share-test`); A transmite a primeira janela da lista a 720p15 por 6 s; B recebe `Peers` com `sharing == true`, faz `Watch(A)`, conta quadros via `take_frame()`; imprime `QUADROS: n  TAMANHO: WxH`; sai com código 1 se n < 10. Use dois `spawn()` no mesmo processo.
- [ ] **Step 2: Run** `cargo run -p novinho-client-voice --example share_test` — Expected: não compila (API ausente).
- [ ] **Step 3: Implement `viewer.rs` e `lib.rs`:** em `RoomEvent::TrackPublished` com `publication.source() == TrackSource::Screenshare` chamar `set_subscribed(false)` e `emit_peers()`; `Peer.sharing` = participante tem publicação Screenshare; `Watch(id)` assina só aquela publicação (e desassina a anterior); em `TrackSubscribed` de vídeo cria `NativeVideoStream::new(track.rtc_track(), Some(1))`, tarefa converte cada quadro com `to_argb` (ABGR→RGBA pela macro `i420_to_abgr`) para um `Vec<u8>` RGBA, guarda no slot global e envia `FrameReady` se o slot estava vazio; `Unwatch`/saída da transmissão limpa o slot e emite `Watching{ok:false}`; `apply_deafen` não pode assinar faixas Screenshare.
- [ ] **Step 4: Run** `docker start novinho-test-lk` e `cargo run -p novinho-client-voice --example share_test` — Expected: `QUADROS: ≥10` e saída 0.
- [ ] **Step 5: Commit** `feat(voice): assistir transmissao e exemplo de teste ponta a ponta`.

### Task 4: Interface (modal, rodapé, AO VIVO, painel do espectador)

**Files:**
- Modify: `crates/client-ui/ui/state.slint`, `crates/client-ui/ui/main.slint`, `crates/client-ui/ui/components/member-row.slint`
- Create: `crates/client-ui/ui/components/share-modal.slint`

**Interfaces:**
- Produces (Slint): `export struct ShareSource { id: string, title: string }`; `export global Share { in-out property <bool> open; in-out property <int> tab; in property <[ShareSource]> windows; in property <[ShareSource]> screens; in-out property <string> selected; in-out property <int> res; /* 0=720p 1=1080p */ in-out property <int> fps; /* 0=15 1=30 2=60 */ in property <bool> sharing; in property <string> watching; in property <image> frame; callback start(); callback stop(); callback watch(string); callback unwatch(); callback refresh(); }`; MemberItem ganha `live: bool`.

- [ ] **Step 1: Implement `share-modal.slint`:** `Modal` existente com título "Compartilhar tela", abas Janelas/Telas (`TabBar`), lista rolável de itens clicáveis (selecionado com `Theme.accent.with-alpha(0.3)`), dois seletores segmentados "Resolução" (720p | 1080p) e "Quadros por segundo" (15 | 30 | 60), botões Transmitir/Cancelar; tudo multiplicado por `Theme.ui-scale`.
- [ ] **Step 2: main.slint:** botão "Transmitir" (ícone de monitor) no cartão "Voz conectada" da barra lateral e "Parar transmissão" quando `Share.sharing`; etiqueta "AO VIVO" (amarela) no `MemberRow` quando `live`, clicável → `Share.watch(id)`; painel do espectador sobre a área central quando `Share.watching != ""` com `Image { source: Share.frame; image-fit: contain }` e botão "Parar de assistir".
- [ ] **Step 3: Verify (compila):** `cargo build -p novinho-client-ui` — Expected: sucesso.
- [ ] **Step 4: Commit** `feat(ui): modal de compartilhar tela, etiqueta AO VIVO e painel do espectador`.

### Task 5: Ligação no app (client-ui main.rs)

**Files:**
- Modify: `crates/client-ui/src/main.rs`

**Interfaces:**
- Consumes: Tasks 1–4.

- [ ] **Step 1: Implement** `wire_share(window, ctx)`: `Share.refresh` e abertura do modal chamam `novinho_client_voice::screen::list_sources()` numa thread, preenchem `windows`/`screens` e, se `selected == ""`, escolhem o primeiro item da lista de janelas (senão o da de telas); `Share.start` envia `VoiceCmd::StartShare{...}` com `ShareQuality{res, fps}` mapeados; `Share.stop` envia `StopShare`; `Share.watch/unwatch` enviam `Watch/Unwatch`; no laço de `VoiceEvent`: `ShareStarted/Stopped` atualizam `Share.sharing` e toasts (`Some(motivo)` → toast de erro); `Peers` preenche `live`; `FrameReady` → `invoke_from_event_loop` lê `take_frame()` e monta `slint::Image::from_rgba8(SharedPixelBuffer)`; `Left` limpa `sharing`/`watching`.
- [ ] **Step 2: Verify (compila e abre):** `cargo build -p novinho-client-ui`; abrir `target\debug\novinho.exe` e conferir, por captura de tela da janela, que o modal abre com a aba Janelas e uma janela já selecionada.
- [ ] **Step 3: Commit** `feat(ui): ligar compartilhamento de tela ao app`.

### Task 6: Medição, release e publicação

**Files:**
- Create: `scripts/share-measure.ps1`, `docs/baseline/etapa8-compartilhar-tela.md`

- [ ] **Step 1: Escrever `share-measure.ps1`:** roda `share_test` (release) para cada combinação 720p15/30/60 e 1080p30/60 e mede CPU total do processo transmissor e do espectador por 20 s (tempo de processador ÷ 20 ÷ núcleos), imprimindo uma tabela.
- [ ] **Step 2: Run** o script e gravar a tabela em `docs/baseline/etapa8-compartilhar-tela.md` com a conclusão (quais combinações sustentam; se 1080p60 do espectador flui).
- [ ] **Step 3: Release:** `cargo build --release -p novinho-client-ui`, copiar `Novinho.exe` para `%LOCALAPPDATA%\Programs\Novinho\` e `dist\`.
- [ ] **Step 4: Commit e push** `feat: compartilhar tela (etapa 8)`.
