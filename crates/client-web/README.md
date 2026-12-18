# Novinho no navegador (base técnica)

Rust → WebAssembly com Leptos (modo CSR). Fica **fora** do workspace do app de PC (tem `[workspace]` próprio),
então nada do app de PC nem do servidor muda de comportamento.

- Build: `trunk build --release` (precisa do alvo `wasm32-unknown-unknown`). Resultado em `dist/`.
- O servidor entrega `dist/` em `/app/` (variável `WEB_DIR`; a imagem Docker já copia para `/usr/local/share/novinho/web`).
- Mesmo endereço do servidor: sem CORS e sem cookies (token no cabeçalho `Authorization`, WebSocket com token na URL).
- `web/livekit-client.umd.js`: SDK oficial do LiveKit 2.26.3 (licença Apache-2.0), carregado só ao entrar numa call.
- Desenvolvimento: `trunk serve` não funciona sozinho por causa do mesmo-endereço; rode o servidor com `WEB_DIR` apontando para `dist/`.
- Telas: **cruas, só de teste**. O visual de verdade depende de aprovação.
