# Marco 3 (Etapa 4) — Convite de servidor por URL: Implementation Plan

> **Execução:** inline (Native), tarefa por tarefa; commits sem coautoria (identidade Caduu0).

**Goal:** Convidar para um servidor por link `https://<host>/invite/{código}` que abre o app (`novinho://`) e mostra o modal "Aceitar convite".

**Spec:** `docs/superpowers/specs/2026-11-20-ui-redesign-design.md` §4.6.

## Escopo
Dentro: clique direito no ícone do servidor (Convidar pessoas = gera e copia o link; Sair do servidor); convite de servidor expira em 7 dias; `GET /invites/{código}/preview` (público); página web `/invite/{código}` e `/download` (texto provisório até a Etapa 10); registro de `novinho://` em HKCU; instância única por named pipe; modal Aceitar / Agora não; convite pendente espera o login.
Fora: "Configurações do servidor" no menu (não existe ainda), convite que cria conta (regra vigente), instalador (Etapa 10), domínio real (Etapa 7).

## Global Constraints
- Convite de conta não expira nem aparece na página pública (`kind = 'guild'` só).
- Preview/página não vazam nada além de nome do servidor e nº de membros; nome do servidor é escapado no HTML.
- Registro do protocolo só em `HKCU\Software\Classes\novinho` (sem admin).
- Sem polling nem animação (CPU ociosa é meta).

## Review Focus
1. Convite expirado/esgotado/inexistente: preview 404, página "convite inválido", join 400.
2. Código com caracteres estranhos na URL não quebra o HTML nem a SQL.
3. Dono não consegue "sair" do próprio servidor (409); membro sai e some da lista.
4. Link com espaço/maiúscula/`novinho://invite/CÓDIGO/` com barra final é entendido.
5. Segundo processo sem conseguir falar com o primeiro (pipe órfão) não deixa o app sem abrir.

### Task 1: servidor
Migration `0006_invite_expiry.sql` (`expires_at BIGINT NULL`); `insert_invite` grava `now+7d` só para `guild`; `join_invite` exige `expires_at IS NULL OR > now`. Proto `InvitePreview{guild_name, members}`. Rotas: `GET /invites/{code}/preview` (sem auth), `GET /invite/{code}` e `GET /download` (HTML), `DELETE /guilds/{id}/members/me` (dono do servidor → 409; audit `guild_leave`). Smoke: preview ok, expirado (UPDATE direto no banco) → 404 + join 400, página contém nome e `novinho://invite/`, nome com `<` escapado, sair.
### Task 2: client-core
`Api::invite_preview(code)`, `Api::leave_guild(id)`, `invite_link(base, code)`, `parse_invite_link(&str) -> Option<String>` (+ testes).
### Task 3: UI menu
Menu flutuante no clique direito (Convidar pessoas / Sair do servidor com confirmação); copiar link com `arboard`; aviso "Link copiado".
### Task 4: protocolo, instância única, modal
`ipc.rs`: registro HKCU, named pipe `\\.\pipe\novinho-ipc-<usuário>`, envio do argumento ao primeiro processo; modal 4 "Aceitar convite"; pendente até logar; janela volta ao primeiro plano.
### Task 5: fechamento
`cargo test --workspace`, smoke, teste real com `novinho.exe novinho://invite/CODE` (já aberto e fechado), commit.
