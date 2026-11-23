-- Melhorias: caderno de pedidos de melhoria do próprio Novinho, em lotes (painel admin).
-- `batch` nulo = lote aberto; número = lote já enviado ao Claude.
CREATE TABLE improvements (
    id         BIGINT PRIMARY KEY,
    body       TEXT NOT NULL DEFAULT '',
    kind       TEXT NOT NULL DEFAULT 'melhoria',
    area       TEXT,
    batch      INT,
    sent_at    BIGINT,
    author     TEXT NOT NULL DEFAULT '',
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL
);
CREATE INDEX improvements_batch_idx ON improvements (batch, created_at);

-- Prints do pedido (os bytes ficam no próprio banco).
CREATE TABLE improvement_files (
    id             BIGINT PRIMARY KEY,
    improvement_id BIGINT NOT NULL REFERENCES improvements(id) ON DELETE CASCADE,
    name           TEXT NOT NULL,
    mime           TEXT NOT NULL,
    data           BYTEA NOT NULL,
    created_at     BIGINT NOT NULL
);
CREATE INDEX improvement_files_item_idx ON improvement_files (improvement_id);
