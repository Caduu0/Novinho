# Etapa 8 — custo do compartilhamento de tela

Medido em 2026-11-20, máquina de 8 núcleos, transmitindo o monitor inteiro (desktop normal, sem jogo),
LiveKit local. CPU em % da máquina inteira. Script: `scripts/share-measure.ps1`.
O espectador medido só recebe e converte para RGBA; o desenho dentro da janela (Slint) não está incluso.

| Qualidade | Transmissor | Espectador | Quadros/s recebidos |
|-----------|------------:|-----------:|--------------------:|
| 720p15    | 2,7 %       | 1,5 %      | 13,8 |
| 720p30    | 3,9 %       | 2,0 %      | 27,4 |
| 720p60    | 6,0 %       | 3,2 %      | 53,9 |
| 1080p30   | 4,2 %       | 2,9 %      | 27,2 |
| 1080p60   | 6,9 %       | 4,6 %      | 54,0 |

Conclusão: todas as combinações são baratas; 1080p60 custa ~7 % de CPU a quem transmite. Falta medir com um
jogo pesado rodando ao fundo (competição por CPU/GPU) e o custo de desenho no app do espectador.
Limitação conhecida: janelas de apps Electron/Chromium (ex.: outros apps) podem não gerar quadros na captura
por janela; captura de monitor funciona.
