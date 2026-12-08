-- Aparência da conta (vale em qualquer PC) e moldura da foto (todos veem).
CREATE TABLE user_looks (
    user_id BIGINT   PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    data    TEXT     NOT NULL DEFAULT '',
    frame   SMALLINT NOT NULL DEFAULT 0
);
