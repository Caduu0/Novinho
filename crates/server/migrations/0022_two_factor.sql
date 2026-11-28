-- Verificação em duas etapas (2FA) e troca de senha obrigatória.
ALTER TABLE users ADD COLUMN totp_secret BYTEA;
ALTER TABLE users ADD COLUMN totp_enabled BOOLEAN NOT NULL DEFAULT FALSE;
-- Último passo de 30 s já aceito: o mesmo código não entra duas vezes.
ALTER TABLE users ADD COLUMN totp_last_step BIGINT NOT NULL DEFAULT 0;
-- Códigos de recuperação: só o hash. Cada um é apagado ao ser usado.
ALTER TABLE users ADD COLUMN recovery_hashes BYTEA[] NOT NULL DEFAULT '{}';
ALTER TABLE users ADD COLUMN must_change_password BOOLEAN NOT NULL DEFAULT FALSE;

-- Meio do login (senha já conferida, falta a 2ª etapa). Vale poucos minutos.
CREATE TABLE mfa_tickets (
    token_hash BYTEA   PRIMARY KEY,
    user_id    BIGINT  NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind       TEXT    NOT NULL CHECK (kind IN ('verify', 'setup')),
    remember   BOOLEAN NOT NULL,
    expires_at BIGINT  NOT NULL
);
CREATE INDEX mfa_tickets_user ON mfa_tickets (user_id);
