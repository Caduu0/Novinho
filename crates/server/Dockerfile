# 1) site do navegador (Rust -> WebAssembly). Se falhar, a imagem do servidor continua saindo sem /app/.
FROM rust:1-slim AS web
RUN rustup target add wasm32-unknown-unknown && apt-get update && apt-get install -y --no-install-recommends curl ca-certificates brotli gzip && rm -rf /var/lib/apt/lists/*
RUN curl -sL https://github.com/trunk-rs/trunk/releases/download/v0.22.2/trunk-x86_64-unknown-linux-gnu.tar.gz | tar xz -C /usr/local/bin
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY vendor ./vendor
WORKDIR /src/crates/client-web
RUN trunk build --release \
 && cd dist && for f in *.wasm *.js *.css *.webmanifest; do brotli -q 11 -k "$f" && gzip -9 -k "$f"; done

FROM rust:1-slim AS build
WORKDIR /src
# o Cargo.lock vai junto: a imagem usa as mesmas versões de bibliotecas que foram testadas
COPY Cargo.toml Cargo.lock ./

COPY crates ./crates
COPY vendor ./vendor
COPY assets ./assets
RUN cargo build --release -p novinho-server

FROM debian:stable-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates wget && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/novinho-server /usr/local/bin/novinho-server
COPY --from=web /src/crates/client-web/dist /usr/local/share/novinho/web
ENV BIND=0.0.0.0:8080
EXPOSE 8080
CMD ["novinho-server"]
