# Plano: mensagem particular (DM)

Implementado (migration 0038). Falta publicar o servidor.

## Como funcionaria

- Ícone discreto no perfil (abaixo do banner, à direita) e "Mensagem" no menu da pessoa.
- Abas no topo da barra: servidor e "DM's" (só com a permissão), com número de não lidas.
- Aba DM's: pessoas à esquerda, chat à direita.
- Mesma tela de chat: texto, fotos, arquivos, respostas, reações, fixadas.
- Aviso do Windows com som, também com o app na bandeja.
- Só duas pessoas por conversa.

## Banco e servidor

- Tabela nova `dm_threads (channel_id, user_a, user_b)`, um par por conversa.
- A conversa é um canal escondido: reaproveita `messages`, anexos, reações e não lidas.
- `channels.guild_id` continua obrigatório (migrations só aditivas): o canal fica no servidor, marcado pela tabela nova.
- Rotas: `POST /dms/{usuario}` (abre ou cria) e `GET /dms`.
- Eventos só para as duas pessoas (`publish_to`, que já existe).

## Cuidado principal: privacidade

Todo lugar que lista ou lê canais precisa esconder DMs de terceiros:
lista de canais, mensagens, busca, anexos, fixadas, não lidas, gateway,
Logs, "Gerenciar mensagens" e o assistente de IA (Galeria e Lixeira mostram os anexos).
Cada um precisa de teste.

## Decisões (2026-12-08)

- Dono e admin não leem DMs.
- Anexos de DM aparecem na Galeria e na Lixeira.
- DM entra no backup.
- Permissão "Mensagens diretas", desligada por padrão. Os dois lados precisam ter.
- Uma permissão só ("Mensagens diretas") libera conversar, fixar e bloquear. Sem permissão separada de bloqueio.
  Bloqueio vale só entre os dois; aviso no lugar do campo; "Desbloquear" em vermelho à direita.
- Lista: conversa mais recente primeiro. Cada pessoa pode fixar 1 no topo (fixar outra substitui).
- Sem criptografia ponta a ponta e sem voz por enquanto.
- Quem não tem a permissão não aparece na lista (histórico guardado).
- Galeria: imagem de DM se usa como as outras, só para quem tem a Galeria.

Telas aprovadas: [prototipo-dm.html](prototipo-dm.html) (3, 5, 6, 7) e [prototipo-dm-v2.html](prototipo-dm-v2.html) (2, 4, 9, 10).
Aprovadas também: [prototipo-dm-v3.html](prototipo-dm-v3.html) (1 e 8).

## Aba "DM" no cartão do membro

Tela: [prototipo-dm-reset.html](prototipo-dm-reset.html). Donos e permissão "Gerenciar DMs".

- Só bloquear, desbloquear, fixar e resetar pelo membro. Mensagens: só os dois participantes veem, sempre.
  Sem "usar como o membro".
- Ações vão para os Logs.
- Reset por dupla: apaga de vez mensagens, fotos e anexos (também da Galeria e Lixeira) e desfixa.
  Os dois veem o aviso. Bloqueio não muda. Todo backup guarda todas as DMs, fotos e anexos existentes na hora; restaurar devolve tudo (teste obrigatório).
- Conta desativada: apagada na lista, no fim; o chat não abre para ninguém.
- Conta apagada: todas as DMs dela são apagadas e o nome some.

## Etapas

1. Servidor: tabela, rotas, regras de acesso e testes.
2. App: lista, abrir conversa, avisos.
3. Bloqueio e fixar no topo.

Peso: grande. O trabalho maior é a privacidade.
