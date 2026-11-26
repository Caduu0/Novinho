# 0.7.2 — anexos no chat, Galeria, Lixeira e subabas de Logs

Aprovado pelo dono em 26/11/2026.

## Subabas de Logs
"Todos" (padrão) · "Administrativos" · "Atividade", dentro da aba Logs. Os filtros Ação e Pessoa
valem dentro de cada uma.
- Atividade: `voice_join`, `voice_leave`, `login_ok`, `message_edit`, `message_delete`.
- Administrativos: todo o resto (inclui tipos novos).
- A separação é feita no servidor (a paginação de 50 continua certa).

## Anexos no chat
- Liberado para todos. Um anexo por mensagem, texto opcional, prévia antes de enviar.
- Três jeitos: botão no canto direito da caixa, Ctrl+V e arrastar para o app.
- Permissão "Ignorar limites" (o dono sempre tem): sem o limite de 2 MB, teto de 25 MB, e pode
  mandar qualquer tipo de arquivo.
- Sem a permissão:
  - imagem (PNG, JPG, WebP) acima de 2 MB é comprimida até caber;
  - GIF acima de 2 MB é recusado;
  - arquivo acima de 2 MB é recusado;
  - programas e scripts são recusados (pela extensão; não examina dentro de ZIP).
- O servidor valida tamanho, tipo e permissão. O app nunca abre um arquivo sozinho.
- Imagem aparece no chat; clicar amplia. GIF fica parado, com a etiqueta "GIF", e anima ao clicar.
- Arquivo aparece como cartão com nome e tamanho; clicar salva onde a pessoa escolher.

## Galeria e Lixeira (painel admin)
- Galeria: subabas "Imagens" e "Arquivos". Entram anexos do chat, fotos de perfil, banners e prints
  das Melhorias. Só permite mover para a Lixeira.
- Lixeira: recuperar; "Apagar de vez" só para o dono (remove os bytes do banco).
- Nada some sozinho: imagem trocada ou removida (foto, banner, print), anexo de mensagem apagada e
  de canal ou categoria excluídos vão para a Lixeira.
- No chat, anexo na Lixeira (ou apagado de vez) vira "Imagem removida" / "Arquivo removido".
- Permissões: abas "Galeria" e "Lixeira" liberadas separadamente em Cargos; o dono sempre vê.
  Quem vê a Galeria move para a Lixeira; quem vê a Lixeira recupera.
- Recuperar: o anexo volta à mensagem, se ela existir. Foto ou banner volta ao perfil só se a
  pessoa não tiver outra imagem no lugar. Nos outros casos volta só para a Galeria.

## Fora do escopo
- Imagens apagadas antes desta versão (não existem mais).
- Backups antigos da VPS não são alterados por "Apagar de vez".
- Antivírus ou análise do conteúdo dos arquivos.

## Abordagem escolhida
Bytes no próprio PostgreSQL (como as fotos de perfil e os prints hoje). A alternativa, arquivos em
disco na VPS, pediria um volume novo no Coolify e deixaria banco e arquivos fora de sincronia.

## Publicação
Servidor (imagem Docker, reimplantar na VPS) e app (tag `v0.7.2`).
