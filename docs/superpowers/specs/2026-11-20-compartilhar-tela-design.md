# Compartilhar tela (etapa 8) — desenho

Data: 2026-11-20. Status: aguardando aprovação do dono do projeto.

## Intenção

Quem está numa call do Novinho transmite uma janela ou um monitor inteiro para os outros da call.
Usos que o usuário pediu: transmitir um jogo enquanto joga, ajudar um amigo vendo a tela dele,
assistir série juntos. O padrão é 720p a 30 fps, para não pesar nem travar; 1080p e 60 fps são
escolha de quem transmite.

## Metas

- Botão "Transmitir" na área da call abre um modal de escolha (fonte e qualidade).
- Quem assiste vê o vídeo dentro da janela do Novinho, sem travar em 720p30.
- Qualquer pessoa na call pode transmitir; várias transmissões ao mesmo tempo são permitidas.
- Medir de verdade o custo (CPU de quem transmite e de quem assiste) e relatar antes de sugerir
  qualquer padrão acima de 720p30.

## Fora do escopo (nesta etapa)

- **Som do compartilhamento** (áudio do sistema ou do app). É a etapa seguinte (8b). Capturar o
  áudio do PC inteiro devolve as vozes da call como eco; a solução correta no Windows é captura
  por processo com exclusão do próprio Novinho. Decisão do assistente (o usuário ainda não
  respondeu sobre isso).
- Janela separada acelerada por placa de vídeo, gravação, anotações, controle remoto, tela cheia.
- Permissão própria para transmitir (por ora todos na call podem).

## Anti-metas

- A transmissão derrubar o FPS do jogo de quem transmite no padrão 720p30.
- Travar ou encher a memória de quem assiste (quadros acumulando).

## Comportamento

**Modal "Compartilhar tela"** (abre ao clicar em Transmitir, só dentro de uma call):
- Duas abas: **Janelas** (janelas abertas no PC) e **Telas** (monitores). A aba Janelas vem
  selecionada e **já com uma janela escolhida** (a primeira da lista que não seja o próprio
  Novinho), para o modal nunca abrir vazio. Sem rótulo de "padrão". (Pedido do usuário; o
  nome da janela que ele citou saiu truncado na transcrição, então vale a regra geral acima.)
- Cada item mostra o título (e miniatura, se for barato de obter).
- **Resolução:** 720p ou 1080p. **Quadros por segundo:** 15, 30 ou 60. Padrão: 720p e 30 fps.
  As duas escolhas são independentes (qualquer combinação).
- Botões "Transmitir" e "Cancelar".

**Quem transmite:** enquanto transmite, o rodapé da call mostra "Transmitindo" e um botão
"Parar". A transmissão para sozinha ao sair da call, ao fechar a janela transmitida ou ao perder
a fonte. O item da pessoa na lista da call ganha a etiqueta "AO VIVO".

**Quem assiste:** ao ver alguém "AO VIVO", clica na etiqueta ou em "Assistir"; o vídeo aparece
na área central no lugar do chat (ou sobre ele), com botão "Parar de assistir". Assiste a uma
transmissão por vez. Quem não clica não baixa vídeo nenhum (assinatura sob demanda).

## Decisões técnicas (escolhas do assistente)

- **Transporte:** LiveKit, como a voz. A faixa de vídeo é publicada com a origem "tela". O
  servidor já emite token com permissão de publicar.
- **Captura:** o capturador de tela/janela da libwebrtc (já vem com o `livekit` 0.12), tipos
  Tela e Janela, com cursor incluído. Lista de fontes por ele mesmo.
- **Envio:** resolução e quadros por segundo conforme a escolha; taxa de bits sugerida (máximos,
  ajustável após as medições): 720p — 1,5 / 2,5 / 4 Mbps para 15 / 30 / 60 fps; 1080p — 2,5 /
  4,5 / 7 Mbps. Preferência do codificador: manter resolução e reduzir quadros se faltar banda.
  Codec (VP8 ou H.264) a decidir pela medição de CPU.
- **Assistir:** receber quadros, converter para RGBA e entregar ao Slint como imagem. Guardar
  só o quadro mais recente (descartar os atrasados) para nunca acumular memória.
- **Interface:** em Slint, nos mesmos padrões de modal, tema e escala do app.

## Medição e critério

Após implementar: medir CPU do transmissor (720p30, 720p60, 1080p30, 1080p60) e de um
espectador, com e sem um jogo/vídeo pesado ao fundo. Se 1080p60 passar a ser sustentável, o
dono decide se vira padrão. Se o espectador em 1080p60 não fluir, relatar e propor (a) limitar
o espectador a 1080p30 ou (b) a janela acelerada por GPU como etapa posterior.

## Abordagens consideradas

1. **Vídeo dentro da janela atual (escolhida):** simples, mesma janela; limite é o desenho por
   software.
2. **Janela separada acelerada por GPU:** aguenta 1080p60 melhor, mas é bem mais trabalho;
   só se a 1 não bastar.
3. **Híbrida:** começar pela 1, medir, e só então decidir pela 2. É o que o plano faz.

## Deixado para quem constrói

Layout exato do modal, miniaturas (se custosas, só títulos), nomes de funções e eventos, onde
guardar o estado "está transmitindo" no cliente e no servidor de presença, e o texto das
mensagens de erro (fonte sumiu, capturador falhou, sem permissão do Windows).
