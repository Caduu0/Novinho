# Marco 1 — Base visual e tela principal: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Substituir a interface atual por uma réplica leve do Discord (janela sem borda, barra de servidores, canais com categorias, chat, membros com presença, rodapé do usuário, "Voz conectada"), com os dados de servidor que isso exige.

**Architecture:** O servidor ganha categorias, campo `avatar`, presença online e estado de voz em memória, tudo empurrado pelo gateway. O `client-core` ganha um módulo puro `view` (iniciais, cor, agrupamento) testável sem UI. A UI é Slint puro: `theme.slint` com tokens, componentes pequenos em `ui/components/`, telas em `ui/screens/`, e `win.rs` isola o código Win32/winit da janela sem borda.

**Tech Stack:** Rust, Slint 1 (renderer por software, winit), axum 0.8, sqlx/Postgres, LiveKit.

**Spec:** `docs/superpowers/specs/2026-11-20-ui-redesign-design.md` (seções 4.1, 4.2, 4.3, 4.7 parcial; marco 1 da seção 6).

## Global Constraints

- Windows; Slint com `renderer-software`; sem WebView; sem animação que mantenha CPU/GPU ocupadas parado; redesenho só sob evento.
- Metas: RAM ociosa < 80 MB; GPU minimizado 0%; CPU em call < 1% (linha de base Discord: 1.042 MB ocioso, 0,45% CPU ocioso, 2,59% em call).
- Paleta escura: fundos `#1e1f22`, `#2b2d31`, `#313338`; acento `#5865f2`; verde `#23a559`; vermelho `#f23f43`. Barra de servidores com 72 px.
- Avatar sem foto: primeira letra de cada nome, só os 2 primeiros nomes, maiúsculas; 1 nome → 1 letra. Cor determinística pelo ID. "Alterar foto" desabilitado com etiqueta "Em breve" (fica para o marco 2; aqui só o campo `avatar` e o componente `Avatar` com imagem opcional).
- Build exige `.cargo/config.toml` (crt-static). Compilar workspace: `cargo build --workspace` (não `--examples`, que não recompila os executáveis).
- Commits com a identidade git do usuário (Caduu0), **sem** `Co-Authored-By`; heredoc pelo Bash, não PowerShell.
- Cargos globais já vigentes (dono > admin > membro); permissões do servidor não mudam neste marco.

## Review Focus

1. Nome com espaços extras, vazio, ou começando por emoji/acento: iniciais não podem quebrar nem ficar vazias (`"  ana  maria "`→`AM`, `"édson"`→`É`, `""`→`?`).
2. Mesmo usuário com duas conexões no gateway: continua online até a última fechar.
3. Usuário em voz cuja conexão cai: o estado de voz some e os outros veem sair.
4. Canal sem categoria (dados antigos): aparece sob "SEM CATEGORIA", nunca some.
5. Tela com escala 150% e janela maximizada/restaurada: layout não corta nem deixa área morta.

---

### Task 1: Spike da janela sem borda (decide o plano B)

**Files:**
- Create: `crates/client-ui/src/win.rs`
- Modify: `crates/client-ui/Cargo.toml` (feature `unstable-winit-030` do `slint`), `crates/client-ui/ui/main.slint`, `crates/client-ui/src/main.rs`

**Interfaces:**
- Produces: `win::begin_drag(&slint::Window)`, `win::begin_resize(&slint::Window, Edge)` com `enum Edge { N, S, E, W, NE, NW, SE, SW }`, `win::minimize/toggle_maximize/close(&slint::Window)`. Slint expõe callbacks `drag-window()`, `resize-window(int)`, `minimize()`, `toggle-maximize()`, `close()`.

- [ ] **Step 1:** Habilitar `no-frame: true` na janela e uma barra de título de 32 px (arrastar, minimizar, maximizar, fechar) usando `with_winit_window` (`drag_window`, `drag_resize_window`, `set_minimized`, `set_maximized`).
- [ ] **Step 2:** Rodar e verificar à mão (com screenshot): arrastar pela barra; redimensionar pelas 8 bordas; maximizar/restaurar; encaixar com Win+setas; escala 150%.
- [ ] **Step 3: Decisão.** Se qualquer item falhar sem correção simples, adotar o plano B: janela com barra nativa e `DwmSetWindowAttribute` (`DWMWA_USE_IMMERSIVE_DARK_MODE` + `DWMWA_CAPTION_COLOR` `#1e1f22`) em `win.rs`, e registrar a decisão em `docs/superpowers/specs/2026-11-20-ui-redesign-design.md` §7.
- [ ] **Step 4:** Commit `spike: janela sem borda` (resultado e decisão na mensagem).

### Task 2: Iniciais, cor e agrupamento (funções puras, TDD)

**Files:**
- Create: `crates/client-core/src/view.rs`; Modify: `crates/client-core/src/lib.rs` (`pub mod view;`)

**Interfaces:**
- Produces: `pub fn initials(display_name: &str) -> String`; `pub fn avatar_color(user_id: i64) -> u32` (RGB, índice em paleta fixa de 8 cores); `pub struct MemberGroup { pub title: String, pub members: Vec<MemberInfo> }`; `pub fn group_members(members: Vec<MemberInfo>) -> Vec<MemberGroup>` — grupos "DONO", "ADMIN", "MEMBROS" (só os não vazios), em cada grupo online antes de offline, depois ordem alfabética sem diferenciar caixa.

- [ ] **Step 1: Testes que falham** em `view.rs`: `initials("Eduardo Silva Souza")=="ES"`, `initials("bia")=="B"`, `initials("  ana   maria ")=="AM"`, `initials("édson lima")=="EL"` ou `"ÉL"` conforme `to_uppercase` (assert `"ÉL"`), `initials("")=="?"`, `avatar_color(7)==avatar_color(7)` e `avatar_color(1)!=avatar_color(2)`, `group_members` com 1 dono online, 1 admin offline, 2 membros (1 online) retorna 3 grupos na ordem e com membro online primeiro.
- [ ] **Step 2:** `cargo test -p novinho-client-core view` → FAIL (funções não definidas).
- [ ] **Step 3:** Implementar as três funções (iniciais: `split_whitespace().take(2)`, primeiro `char` em maiúsculas de cada).
- [ ] **Step 4:** `cargo test -p novinho-client-core view` → PASS.
- [ ] **Step 5:** Commit `feat(client-core): iniciais, cor e agrupamento de membros`.

### Task 3: Proto e banco — avatar, categorias, presença, voz

**Files:**
- Modify: `crates/proto/src/lib.rs`
- Create: `crates/server/migrations/0004_categories_avatar.sql`

**Interfaces:**
- Produces (proto): `User.avatar: Option<String>` (`#[serde(default)]`); `struct Category { id: Id, guild_id: Id, name: String, position: i32 }`; `Channel.category_id: Option<Id>` e `Channel.position: i32`; `struct MemberInfo { user: User, online: bool }`; `struct VoiceState { channel_id: Id, user: User }`; `struct VoiceStateReq { channel_id: Option<Id> }`; novos `Event`: `PresenceUpdate { user_id: Id, online: bool }`, `VoiceUpdate { guild_id: Id, channel_id: Option<Id>, user: User }` (channel `None` = saiu), `CategoryCreate(Category)`. `Event::Ready` ganha `online: Vec<Id>` (ids online entre os membros das guilds do usuário).
- Migration: `users.avatar TEXT NULL`; tabela `categories(id, guild_id, name, position, created_at)`; `channels.category_id BIGINT NULL REFERENCES categories ON DELETE SET NULL`, `channels.position INT NOT NULL DEFAULT 0`. Para cada guild existente criar categorias "Canais de texto" e "Canais de voz" e atribuir os canais por `kind`.

- [ ] **Step 1:** Escrever a migration e os tipos do proto; `cargo build --workspace` compila (corrigir construtores de `User`/`Channel` quebrados).
- [ ] **Step 2:** Commit `feat: proto e migration de avatar, categorias, presença e voz`.

### Task 4: API de categorias e canais ordenados

**Files:**
- Modify: `crates/server/src/api.rs`, `scripts/smoke.ps1`

**Interfaces:**
- Produces: `GET /guilds/{id}/categories -> Vec<Category>`; `POST /guilds/{id}/categories {name} -> Category` (admin do servidor; publica `CategoryCreate`); `CreateChannelReq` ganha `category_id: Option<Id>`; `GET /guilds/{id}/channels` ordena por `position, id`; `create_guild` cria as categorias "Canais de texto" e "Canais de voz" e atribui `#geral`/`Voz`.

- [ ] **Step 1: Teste (smoke.ps1, nova seção)** que falha: criar guild → `categories` tem 2 itens ("Canais de texto","Canais de voz"); canal `geral` tem `category_id` da primeira; membro comum recebe 404/403 ao criar categoria; admin cria categoria e novo canal nela.
- [ ] **Step 2:** Rodar o smoke contra Postgres novo → FAIL.
- [ ] **Step 3:** Implementar os handlers e ajustar as queries.
- [ ] **Step 4:** Rodar o smoke → PASS (todas as seções antigas continuam verdes).
- [ ] **Step 5:** Commit `feat(server): categorias de canais`.

### Task 5: Presença online e estado de voz no servidor

**Files:**
- Create: `crates/server/src/presence.rs`; Modify: `crates/server/src/app.rs`, `gateway.rs`, `api.rs`, `scripts/smoke.ps1`

**Interfaces:**
- Produces: `pub struct Presence` (em `AppState.presence: Arc<Presence>`) com `connect(user_id) -> bool` (true se virou online), `disconnect(user_id) -> bool` (true se virou offline, só quando a contagem de conexões chega a 0), `online_ids() -> HashSet<Id>`, `set_voice(user_id, Option<Id>) -> Option<Id>` (devolve o canal anterior), `voice_of(user_id) -> Option<Id>`, `voice_in_guild(channel_ids) -> Vec<(Id /*channel*/, Id /*user*/)>`; `GET /guilds/{id}/members -> Vec<MemberInfo>`; `GET /guilds/{id}/voice-states -> Vec<VoiceState>`; `PUT /voice/state {channel_id}` (membro do servidor do canal; troca/sai; publica `VoiceUpdate` para a guild). Gateway: ao conectar `connect` + `PresenceUpdate{online:true}` por guild do usuário (se mudou); ao fechar `disconnect` + `PresenceUpdate{false}` e, se estava em voz, `set_voice(None)` + `VoiceUpdate`.

- [ ] **Step 1: Testes unitários** em `presence.rs` (`#[cfg(test)]`): duas conexões do mesmo usuário → `disconnect` devolve `false` na primeira e `true` na segunda; `set_voice(u, Some(5))` devolve `None` e depois `Some(5)` ao mudar para `Some(6)`.
- [ ] **Step 2:** `cargo test -p novinho-server presence` → FAIL; implementar; PASS.
- [ ] **Step 3: Smoke (nova seção)**: bia conecta no gateway → `GET members` mostra `online:true`; fechar o websocket → `online:false`; `PUT /voice/state` coloca bia no canal e `voice-states` lista; fechar o gateway dela limpa o estado; usuário de outra guild recebe 404 ao tentar `PUT /voice/state` num canal que não é seu.
- [ ] **Step 4:** Implementar endpoints e gateway; smoke completo → PASS.
- [ ] **Step 5:** Commit `feat(server): presença online e estado de voz`.

### Task 6: `client-core` — dados novos

**Files:**
- Modify: `crates/client-core/src/lib.rs`

**Interfaces:**
- Consumes: endpoints da Task 4/5.
- Produces: `Api::categories(guild) -> Result<Vec<Category>, String>`, `Api::members(guild) -> Result<Vec<MemberInfo>, String>`, `Api::voice_states(guild) -> Result<Vec<VoiceState>, String>`, `Api::set_voice_state(Option<Id>) -> Result<(), String>`.

- [ ] **Step 1:** Implementar os quatro métodos seguindo o padrão de `Api::channels`.
- [ ] **Step 2:** `cargo build --workspace` compila; commit `feat(client-core): categorias, membros e estado de voz`.

### Task 7: Tema e componentes Slint

**Files:**
- Create: `crates/client-ui/ui/theme.slint`, `ui/components/avatar.slint`, `server-icon.slint`, `channel-row.slint`, `category-header.slint`, `member-row.slint`, `button.slint`, `text-field.slint`, `icon-button.slint`, `modal.slint`
- Modify: `crates/client-ui/build.rs` (sem `std-widgets`; remover estilo fluent)

**Interfaces:**
- Produces: `global Theme` (cores da Global Constraints, `radius`, `font-size-*`); `Avatar { in name-initials: string; in color: color; in size: length; in image: image; in online: bool; in show-status: bool }` (círculo com iniciais; se `image` não vazia, desenha a imagem); `ServerIcon { in label; in selected; in color; callback clicked(); callback right-clicked() }`; `ChannelRow { in name; in voice; in selected; callback clicked() }`; `CategoryHeader { in title; in collapsed; callback toggled(); callback add-clicked() }`; `MemberRow { in name; in initials; in color; in online }`; `IconButton { in icon-text; in active; in danger; callback clicked() }`; `Button`, `TextField` (campo de texto próprio sobre `TextInput`), `Modal` (fundo escurecido + cartão).
- [ ] **Step 1:** Criar os componentes e uma janela de teste (`ui/gallery.slint`, só em dev) exibindo todos; screenshot e conferir contra a referência do vídeo.
- [ ] **Step 2:** Commit `feat(client-ui): tema e componentes`.

### Task 8: Casca da janela e tela principal

**Files:**
- Create: `crates/client-ui/ui/screens/main-screen.slint`, `ui/screens/home.slint`
- Modify: `crates/client-ui/ui/main.slint`, `src/main.rs`

**Interfaces:**
- Consumes: componentes da Task 7; `win` da Task 1; `view` da Task 2; `Api` da Task 6.
- Produces: estruturas Slint `GuildItem{id,name,initials,color}`, `CategoryItem{id,title,collapsed}`, `ChannelItem{id,name,voice,category-id,voice-users:[VoiceUserItem]}`, `MemberItem{name,initials,color,online,group}`; propriedades `categories`, `channels`, `members`, `me`, `voice-channel-name`; callbacks `toggle-category(string)`, `select-guild`, `select-channel`, `send-message`, `toggle-members-panel()`.

- [ ] **Step 1:** Layout: barra de título (Task 1) + barra de servidores 72 px (Início, servidores, "+") + coluna de canais com categorias recolhíveis e usuários de voz sob cada canal de voz + chat + lista de membros recolhível agrupada com `group_members`. Início mostra "Amigos e mensagens diretas: em breve".
- [ ] **Step 2:** Rodapé do usuário (avatar com status, nome, mic, fone, engrenagem) e bloco "Voz conectada" (canal, sair) acima dele, ligados ao motor de voz existente; ao entrar/sair da voz chamar `Api::set_voice_state`.
- [ ] **Step 3:** Em `main.rs`, tratar os eventos `PresenceUpdate`, `VoiceUpdate`, `CategoryCreate` atualizando estado e UI; recarregar membros/voz/categorias ao trocar de servidor e no `Ready`.
- [ ] **Step 4: Verificação (servidor + LiveKit + Postgres locais)**: screenshot da tela principal conferida contra a referência; segundo cliente (bia) entra e fica online na lista; entra em voz e aparece sob o canal de voz; recolher categoria esconde seus canais; maximizar/restaurar e escala 150% sem cortes.
- [ ] **Step 5:** Commit `feat(client-ui): tela principal estilo Discord`.

### Task 9: Tela de login e remoção do legado

**Files:**
- Modify: `crates/client-ui/ui/main.slint` (login), `ui/screens/`; remover o código antigo de `main.slint` não usado

- [ ] **Step 1:** Login/registro com `TextField`/`Button` próprios, mesma paleta, centralizado; troca "Entrar" ↔ "Tenho um convite".
- [ ] **Step 2:** Verificar fluxo completo (registrar com convite, logar, sair) com screenshot; remover componentes e propriedades órfãs.
- [ ] **Step 3:** Commit `feat(client-ui): login no novo visual`.

### Task 10: Medição e fechamento do marco

**Files:**
- Create: `docs/baseline/novinho-marco1.md`

- [ ] **Step 1:** `cargo build --release -p novinho-client-ui`; medir RAM ociosa e em call (script `measure-discord.ps1` adaptado por nome de processo `novinho`), tamanho do `.exe`.
- [ ] **Step 2:** Registrar números contra as metas e contra a linha de base do Discord em `docs/baseline/novinho-marco1.md`; se RAM ociosa ≥ 80 MB, listar as 3 maiores causas encontradas.
- [ ] **Step 3:** `cargo test --workspace`, smoke completo, `code-review-graph update`; commit `docs: medição do marco 1`.
