# Marco 2 (Etapa 3) — Perfil, configurações e painel admin: Implementation Plan

> **Execução:** inline (Native), tarefa por tarefa, TDD onde há lógica; commits sem coautoria (identidade Caduu0).

**Goal:** Página cheia de perfil/configurações e painel admin (visão geral, membros, servidores, convites, logs) para dono/admin, com registro de auditoria no servidor.

**Architecture:** Servidor ganha tabela `audit_log` (escrita por um helper chamado nos handlers existentes) e endpoints `/admin/*`. `client-core` ganha os métodos. A UI troca o modal provisório da engrenagem por uma página cheia (`settings.slint`) e um painel admin (`admin.slint`) com abas, em Slint puro, reaproveitando os componentes do Marco 1.

**Spec:** `docs/superpowers/specs/2026-11-20-ui-redesign-design.md` §4.4, §4.5, §4.7 (audit_log) e §4.3 (foto em breve).

## Escopo (não sair daqui)
Dentro: perfil (nome, senha, apagar conta, "Alterar foto" desabilitado "Em breve"); voz (liga/desliga PTT); convite de conta com nº de usos; painel admin com 5 abas; audit_log.
Fora (ficam "Em breve" na tela, sem implementar): escolha de dispositivos de áudio, trocar a tecla PTT, tamanho da interface, notificações, upload de foto, expiração de convite e URL de convite (Etapa 4).

## Global Constraints
- Permissões já vigentes: dono faz tudo; admin só gerencia membro; membro só a si. O painel só oferece o que a pessoa pode fazer, e o servidor continua sendo a autoridade (403).
- Logs só de auditoria, nunca conteúdo de mensagens.
- Sem animação contínua; Slint puro; ícones por `Path`.
- Build/teste a partir de `D:\Novinho`. Smoke: `scripts\dev-server.ps1 -Reset` + `scripts\smoke.ps1`.

## Review Focus
1. Admin não pode remover dono/admin nem pela API (403), mesmo que a UI esconda o botão.
2. Dono apaga o próprio servidor/conta de outro: `audit_log` guarda o texto do alvo (o alvo pode deixar de existir).
3. Paginação de logs: página além do fim devolve lista vazia, não erro.
4. Revogar convite já usado/inexistente: 404 limpo.
5. Falha de login registrada sem vazar a senha tentada.

---

### Task 1: audit_log no servidor
**Files:** Create `crates/server/migrations/0005_audit_log.sql`, `crates/server/src/audit.rs`; Modify `main.rs` (mod), `api.rs`, `scripts/smoke.ps1`; proto `AuditEntry`.
**Interfaces — Produces:** tabela `audit_log(id BIGINT PK, ts BIGINT, actor_id BIGINT NULL, actor_name TEXT, action TEXT, target TEXT, detail TEXT)`; `audit::record(st:&AppState, actor:Option<&User>, action:&str, target:&str, detail:&str)` (nunca falha o handler: erro só vira log); proto `AuditEntry{id,ts,actor_name,action,target,detail}`; `GET /admin/logs?action=&actor=&before=&limit=` (dono/admin; `before` = id do último item da página anterior; limit padrão 50, máx 200; mais novo primeiro).
Ações gravadas: `register`, `login_ok`, `login_fail`, `invite_create`, `invite_use`, `invite_revoke`, `role_change`, `user_delete`, `guild_create`, `guild_delete`, `channel_create`, `guild_join`.
- [ ] Smoke (falha primeiro): após registrar/convidar/mudar cargo, `GET /admin/logs` contém `register`, `invite_create`, `role_change`; membro comum recebe 403; `before` além do fim retorna lista vazia; `login_fail` aparece sem a senha.
- [ ] Implementar migration, `audit.rs`, chamadas nos handlers e endpoint; smoke verde; commit.

### Task 2: endpoints admin (visão geral, servidores, convites)
**Files:** `crates/server/src/api.rs`, proto, `scripts/smoke.ps1`.
**Interfaces — Produces (proto):** `Overview{users,guilds,channels,messages,online}`; `AdminGuild{id,name,owner_name,members}`; `AdminInvite{code,created_by_name,uses_left,created_at}`. Rotas: `GET /admin/overview`, `GET /admin/guilds`, `DELETE /admin/guilds/{id}` (só dono), `GET /admin/invites` (convites de conta ativos, `uses_left>0`), `DELETE /admin/invites/{code}` (revoga; 404 se não existe). `POST /admin/invites` já existe (`uses`).
- [ ] Smoke (falha primeiro): admin lê overview/guilds/invites; admin recebe 403 em `DELETE /admin/guilds/{id}`; dono apaga e a guild some; revogar convite duas vezes → 404 na segunda; `guild_delete` e `invite_revoke` aparecem nos logs.
- [ ] Implementar; smoke verde; commit.

### Task 3: client-core
**Files:** `crates/client-core/src/lib.rs`.
**Interfaces — Produces:** `Api::change_password(current,new)`, `Api::delete_me(password)`, `Api::overview()`, `Api::admin_guilds()`, `Api::delete_guild(id)`, `Api::admin_invites()`, `Api::revoke_invite(code)`, `Api::logs(action:Option<&str>, actor:Option<&str>, before:Option<Id>) -> Vec<AuditEntry>`, `Api::create_account_invite_n(uses:i32)`. `list_users`, `set_role`, `delete_user`, `update_display_name` já existem.
- [ ] Implementar seguindo o padrão atual; `cargo build --workspace`; commit.

### Task 4: página de perfil/configurações
**Files:** Create `ui/screens/settings.slint`, `ui/components/switch.slint`, `ui/components/nav-item.slint`; Modify `ui/main.slint`, `src/main.rs`.
**Interfaces:** página cheia (cobre a tela abaixo da barra de título) aberta pela engrenagem; menu esquerdo: Minha conta, Voz e vídeo, Aparência (Em breve), Notificações (Em breve), Sair; botão ✕ para fechar.
- Minha conta: cartão com faixa colorida (cor do avatar), `Avatar` grande com iniciais, nome; "Alterar foto" desabilitado com etiqueta "Em breve"; campo nome de exibição + Salvar; senha atual/nova + Alterar; "Apagar minha conta" com confirmação digitando a senha.
- Voz e vídeo: `Switch` Push-to-talk (liga `set-ptt`), texto "Tecla: Ctrl direito" e "Dispositivos: Em breve".
- Dono/admin: seção "Convite de conta" (usos 1–100, Gerar, mostra o código) e botão "Abrir painel admin".
- [ ] Construir a tela, ligar callbacks no `main.rs` (erros/sucesso numa linha de status da página); remover o modal provisório da engrenagem; capturar tela e conferir; commit.

### Task 5: painel admin
**Files:** Create `ui/screens/admin.slint`, `ui/components/tab-bar.slint`, `ui/components/data-row.slint`; Modify `ui/main.slint`, `src/main.rs`.
**Interfaces:** painel em página cheia aberto por "Abrir painel admin"; abas **Visão geral** (6 cartões de contagem), **Membros** (lista com cargo; dono: Promover/Rebaixar/Remover; admin: Remover só membros; botões só aparecem quando permitido), **Servidores** (nome, dono, nº de membros; dono: Apagar com confirmação), **Convites** (ativos, usos restantes, Revogar), **Logs** (lista, filtro por ação e por pessoa, "Carregar mais" usando `before`).
- [ ] Construir abas e ligar a `Api`; ações destrutivas pedem confirmação em `Modal`; atualizar a lista após cada ação; capturar telas de cada aba (com dados de `seed-dev.ps1`); commit.

### Task 6: fechamento
- [ ] `cargo test --workspace`, smoke completo, `cargo build --release -p novinho-client-ui`; conferir como admin (não dono) que ações proibidas não aparecem e o servidor responde 403; atualizar `docs/baseline/novinho-marco1.md` só se a RAM mudar muito; commit final e relatório com rulings.
