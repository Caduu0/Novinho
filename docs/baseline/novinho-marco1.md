# Medição do Marco 1 (release, Windows, escala 125%, 8 núcleos)

Build: `cargo build --release -p novinho-client-ui`. Sessão logada no servidor de teste local, servidor com 4 membros, 2 conectados.

| Cenário | Novinho | Meta (seção 5) | Discord (linha de base) |
|---|---|---|---|
| RAM ociosa (working set) | 44,5 MB | < 80 MB | ~1.042 MB |
| RAM privada ociosa | 12,8 MB | — | ~808 MB |
| CPU ociosa (janela visível) | 0,63% | — | 0,45% (pico 3,78%) |
| CPU minimizado | 0,41% | ~0 | — |
| Tamanho do .exe | 32 MB | — | — |
| Em call | não medido (sem LiveKit local nesta rodada) | < 1% | 2,59% |

## Observações
- RAM: ~23x menor que o Discord; bem abaixo da meta.
- CPU ociosa (0,63% de 8 núcleos ≈ 5% de um núcleo) ficou **acima** do Discord e minimizado ainda gasta 0,41%. Como minimizado não redesenha, a causa provável está fora da renderização: threads de rede/laço de eventos (laço do gateway com `recv_timeout(1s)`, reconexão, tungstenite). Candidato a investigar antes do Marco 2: trocar o laço por canal bloqueante sem timeout e conferir wakeups por thread.
- Voz em call: repetir a medição com LiveKit local (`livekit-server --dev`).
