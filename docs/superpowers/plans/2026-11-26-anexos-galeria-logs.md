# 0.7.2 — plano de implementação

> Execução na própria sessão (superpowers:executing-plans). O dono autorizou começar sem revisar o plano.

**Spec:** `docs/superpowers/specs/2026-11-26-anexos-galeria-logs-design.md`
**Restrições:** 2 MB sem "Ignorar limites", 25 MB com; um anexo por mensagem; "apagar de vez" só o dono;
Admin base não ganha as permissões novas; commits sem coautoria.

## Decisões
- Tabela `media`: anexos do chat (vivos com `trashed_at` nulo) e tudo que está na Lixeira.
  Foto/banner em uso continuam em `users`; prints em uso, em `improvement_files`.
- Gatilhos no banco copiam para a Lixeira foto, banner e print removidos, e marcam o anexo quando a
  mensagem é apagada (inclusive em cascata).
- `messages.attach_image`: nulo = sem anexo; sem linha viva em `media` = "removido".
- Upload: `POST /channels/{id}/attachments`, corpo `[u32 LE tamanho do JSON][JSON {name, content}][bytes]`.
- Regras puras (limite, extensão bloqueada, nome limpo, tipo de imagem, categoria do log) em
  `novinho-proto`, usadas por servidor e app.

## Tarefas
1. proto: permissões `admin_tab_gallery`, `admin_tab_trash` (abas 7 e 8), `ignore_limits`;
   `Attachment`, `MediaItem`, regras puras + testes.
2. servidor: `?category=admin|activity` em `/admin/logs`.
3. servidor: migração 0021, `media.rs` (upload, download, listar, lixeira, recuperar, apagar) + teste
   de integração contra o Postgres de teste.
4. client-core: chamadas novas, compressão de imagem + testes.
5. app: subabas de Logs.
6. app: anexar (botão, Ctrl+V, arrastar), prévia, imagem/cartão no chat, ampliar, salvar.
7. app: abas Galeria e Lixeira.
8. testes, conferência das telas, versão 0.7.2, tag.

## Riscos a conferir (cada um com teste)
- Nome malicioso (`..\`, caractere que inverte o texto, `a.exe.` com ponto no fim).
- Baixar anexo de canal restrito sem acesso ou anexo que está na Lixeira.
- Excluir canal, categoria ou conta: os arquivos vão para a Lixeira.
- Recuperar foto de perfil quando a pessoa já tem outra.
- "Apagar de vez" por quem não é dono, ou de item fora da Lixeira.
