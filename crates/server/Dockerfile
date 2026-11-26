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
ENV BIND=0.0.0.0:8080
EXPOSE 8080
CMD ["novinho-server"]
