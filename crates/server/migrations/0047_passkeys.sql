-- Chaves de segurança (WebAuthn): Windows Hello (PIN/senha) e iPhone (Face ID). Só a chave pública fica aqui.
CREATE TABLE passkeys (
    id         BIGINT  PRIMARY KEY,
    user_id    BIGINT  NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    cred_id    BYTEA   NOT NULL UNIQUE,
    public_key BYTEA   NOT NULL,           -- ponto P-256 sem compressão (0x04 || X || Y)
    sign_count BIGINT  NOT NULL DEFAULT 0,
    name       TEXT    NOT NULL,
    kind       TEXT    NOT NULL DEFAULT 'pc',
    created_at BIGINT  NOT NULL,
    last_used  BIGINT
);
CREATE INDEX passkeys_user ON passkeys (user_id);

-- Desafios de uso único (cadastro e login). Vivem poucos minutos.
CREATE TABLE passkey_challenges (
    challenge  BYTEA   PRIMARY KEY,
    user_id    BIGINT  NOT NULL,
    purpose    TEXT    NOT NULL,           -- 'register' ou 'login'
    expires_at BIGINT  NOT NULL
);
