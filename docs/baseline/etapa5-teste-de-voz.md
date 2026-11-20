# Etapa 5 — Teste de voz (áudio real, PTT, indicador de fala)

## Sozinho, neste PC (use fones para não dar eco)
```powershell
scripts\dev-livekit.ps1          # LiveKit local (Docker)
scripts\dev-server.ps1 -Reset    # servidor local
scripts\seed-dev.ps1             # eduardo/bia/carlos/dani + servidor "Amigos do Novinho"
target\debug\novinho.exe         # app 1 (eduardo)
scripts\second-client.ps1        # app 2 (bia)
```
Nos dois apps: clique no canal **Voz**.

| # | Teste | Esperado | Resultado |
|---|-------|----------|-----------|
| 1 | Entrar em Voz nos dois apps | "Voz conectada"; os dois nomes sob **Voz** nos dois apps | ok (automatizado, 20/11) |
| 2 | Falar no app 1 | App 2 **ouve**; app 2 acende o indicador de fala de eduardo | pendente (precisa de gente) |
| 3 | Mutar (microfone do rodapé) no app 1 e falar | App 2 não ouve; indicador não acende | pendente |
| 4 | Ensurdecer no app 2 | App 2 não ouve ninguém | pendente |
| 5 | Ligar Push-to-talk (Configurações → Voz) e falar sem segurar | Ninguém ouve | pendente |
| 6 | Segurar **Ctrl direito** e falar | Ouvem; indicador acende só enquanto segura | pendente |
| 7 | Sair da voz (X) | Nome some da lista nos dois apps | pendente |
| 8 | Fechar o app 1 na marra (encerrar processo) | Nome some do app 2 em poucos segundos | pendente |

Observação do teste automatizado: o LiveKit registrou `speakersChanged` com nível de áudio do participante,
ou seja, o microfone está capturando e publicando.

## Com um amigo (precisa de LiveKit e servidor acessíveis pela internet → Etapa 7)
Repetir 2–8 com o amigo em outra rede (NAT diferente). Anotar: qualidade, latência percebida, eco,
corte de fala, e se o PTT funciona com jogo em tela cheia.
