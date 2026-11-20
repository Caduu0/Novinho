# Novinho — redesenho completo da interface

Data: 2026-11-20. Referência visual: tutorial "Como Usar o DISCORD" (Me Ensina, youtube 5jJbMVzrToc) + Discord desktop.

## 1. Intenção

A interface atual é básica. O Novinho deve ter a cara e o fluxo do Discord (que os amigos já conhecem), mas rodando muito mais leve: Slint com renderer por software, sem webview, sem animação contínua, redesenho só sob evento. Metas da seção 5 do plano continuam valendo (RAM ociosa < 80 MB, 0% GPU minimizado).

Entram junto, porque mudam as telas: convite de servidor por URL (clique direito), perfil/configurações do usuário, e painel admin (membros, servidores, convites, logs).

## 2. Objetivos / não-objetivos / anti-objetivos

**Objetivos**
- Reconhecível como "Discord": barra de servidores, canais com categorias, chat, lista de membros, rodapé do usuário, configurações em página cheia.
- Convite de servidor = URL clicável + modal "Aceitar convite" (igual Discord).
- Convite de conta, perfil e painel admin ficam no perfil de dono/admin.
- Consumo de CPU/RAM/GPU abaixo do Discord em todos os cenários medidos na Fase 0.

**Não-objetivos (por enquanto)**
- Upload de foto de perfil (só a função pré-pronta, ver 4.3).
- Amigos e mensagens diretas (a tela Início mostra "Em breve").
- Temas claro/escuro, emoji, threads, anexos, E2EE.

**Anti-objetivos (seria falha mesmo funcionando)**
- Qualquer WebView/Electron; qualquer animação que mantenha CPU/GPU ocupadas parado.
- Convite de servidor que crie conta; admin gerenciando dono/outro admin (regra de cargos já vigente).

## 3. Abordagens consideradas

- **A. Slint puro, componentes próprios, janela sem borda com barra própria (escolhida pelo Eduardo).** Mais leve, visual total, mantém renderer por software. Custa mais no começo.
- B. Slint com std-widgets estilizados: mais rápido, mas visual limitado e mais pesado.
- C. WebView: descartada, contradiz o objetivo.

## 4. Design

### 4.1 Base visual
- Tokens de cor/tipografia/raio em um único `theme.slint` (paleta escura estilo Discord: fundos `#1e1f22/#2b2d31/#313338`, acento `#5865f2`, verde `#23a559`, vermelho `#f23f43`).
- Componentes próprios reutilizáveis: `ServerIcon`, `ChannelRow`, `CategoryHeader`, `MemberRow`, `Avatar`, `Button`, `TextField`, `Switch`, `ContextMenu`, `Modal`, `Toast`, `SettingsCard`.
- Janela **sem borda** com barra de título própria (arrastar, minimizar, maximizar, fechar, redimensionar pelas bordas).

### 4.2 Tela principal (3 colunas + membros)
- **Barra de servidores** (72 px): Início, servidores redondos, "+" (criar/entrar com código), sem bússola.
- **Coluna de canais**: nome do servidor no topo, canais agrupados em **categorias** recolhíveis (Texto, Voz, ou criadas pelo admin do servidor), usuários de cada canal de voz listados embaixo dele, "Convidar pessoas" no topo.
- **Rodapé do usuário** (sobre a coluna de canais): avatar com bolinha de status, nome, mic, fone, engrenagem. Em call, bloco **"Voz conectada"** acima dele (canal, sair, mudo, surdo, PTT).
- **Chat**: cabeçalho `# canal`, histórico, campo "Mensagem em #canal".
- **Lista de membros** (direita, recolhível): agrupada por cargo global (Dono, Admin, Membros), com online/offline.
- **Início**: tela de boas-vindas com "Amigos e mensagens diretas: em breve".

### 4.3 Avatar / foto de perfil (decidido)
- Sem foto: círculo colorido com **a primeira letra de cada nome, só os 2 primeiros nomes**, maiúsculas. Um nome só → 1 letra. Ex.: "Eduardo Silva Souza" → `ES`; "bia" → `B`.
- Cor do círculo determinística pelo ID do usuário (paleta fixa).
- Botão **"Alterar foto"** desabilitado com etiqueta **"Em breve"**. Coluna `avatar` (nullable) já existe em `users` e no `User` do proto; o componente `Avatar` já aceita imagem opcional, então ligar o upload depois não exige migração nem refatoração de UI.

### 4.4 Perfil e configurações (página cheia, estilo Discord)
- Menu esquerdo: **Minha conta**, Aparência (só tamanho da interface), **Voz e vídeo** (dispositivos, tecla PTT, supressão de ruído), Notificações (stub), Sair.
- Minha conta: cartão com faixa colorida, avatar, nome; campos nome de exibição (editar), senha (mudar), apagar conta.
- **Dono/admin** veem no perfil: **Convite de conta** (gerar link/código, usos) e botão **"Abrir painel admin"**.

### 4.5 Painel admin (dono e admin)
Abas: **Visão geral** (contagens), **Membros** (lista com cargo; dono: promover/rebaixar/remover; admin: remover só membros), **Servidores** (todos, nº de membros; dono: apagar), **Convites** (de conta, ativos, revogar), **Logs**.
- **Logs = registro de auditoria** novo no servidor: tabela `audit_log(id, ts, actor_id, action, target, detail)`. Eventos: cadastro, login falho/ok, convite criado/usado/revogado, mudança de cargo, conta removida, servidor criado/apagado, canal criado/apagado, entrada/saída de servidor. Filtro por ação e pessoa; paginação.
- Permissões respeitam a matriz dono > admin > membro já implementada; o painel só mostra o que a pessoa pode fazer.

### 4.6 Convite de servidor por URL
- Clique direito no ícone do servidor → menu: **Convidar pessoas** (gera e copia a URL), Sair do servidor (e, para dono/admin do servidor, Configurações).
- URL: `https://novinho.caduu.com.br/invite/{código}`. Expira em 7 dias (padrão), usos configuráveis.
- O servidor responde essa URL com uma **página web mínima** (HTML estático gerado no axum): nome do servidor, nº de membros, botão **"Abrir no Novinho"** (`novinho://invite/{código}`) e link de download (`/download`).
- O app registra o protocolo `novinho://` no registro do usuário (HKCU, sem admin) e é **instância única**: um segundo processo repassa a URL ao primeiro por pipe local e sai.
- No app, abre o **modal "Aceitar convite"** (servidor, membros, **Aceitar** / **Agora não**). Se a pessoa não estiver logada, o convite fica pendente e o modal aparece após o login. Convite não cria conta (regra vigente).
- API nova pública: `GET /invites/{código}/preview`.

### 4.7 Mudanças de servidor/banco (resumo)
`users.avatar` (nullable), `categories` + `channels.category_id/position`, `audit_log`, `invites.expires_at`, presença online/offline derivada das conexões do gateway (sem persistir), endpoints admin (`/admin/guilds`, `/admin/logs`, `/admin/invites`).

## 5. Restrições
Windows, Slint software renderer, sem GPU, sem webview; commits com identidade do usuário e sem coautoria; build exige `.cargo/config.toml` (crt-static).

## 6. Ordem de entrega (cada marco testável e commitado)
1. **Base visual + tela principal**: tema, componentes, janela sem borda, categorias, membros, rodapé, "Voz conectada". Inclui `users.avatar`, categorias e presença.
2. **Perfil, configurações e painel admin** (inclui audit log no servidor).
3. **Convite por URL**: menu de clique direito, preview/página web, protocolo, instância única, modal.

## 7. Riscos
- Janela sem borda no Slint: redimensionar pelas bordas e snap do Windows podem exigir código Win32 extra. **Mitigação:** spike de 1 dia no começo do marco 1; plano B = barra nativa escurecida via DWM.
- Recorte redondo de imagens no renderer por software (avatares futuros): círculos de iniciais são vetor puro e não sofrem; testar quando entrar foto.
- Menu de contexto e popups no software renderer: usar `PopupWindow` próprio e validar.

## 8. Decisões minhas (revisáveis)
- Início sem amigos/DMs ("Em breve"); só tema escuro; presença online/offline inclusa; convite expira em 7 dias; registro do protocolo por HKCU na primeira execução; logs só de auditoria (sem conteúdo de mensagens); sem "bússola"/descobrir servidores.

## 9. O que fica para quem constrói
Medidas exatas e cores finais dos componentes; texto das telas; paginação dos logs; ordem exata dos itens do menu de contexto.
