-- Planos de fundo e sons de cada conta, para valerem em qualquer PC. `data` vazio = removido.
CREATE TABLE user_files (
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name    TEXT   NOT NULL,
    hash    TEXT   NOT NULL,
    data    BYTEA  NOT NULL,
    PRIMARY KEY (user_id, name)
);
