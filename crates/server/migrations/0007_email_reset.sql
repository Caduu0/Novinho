-- E-mail da conta (obrigatório no cadastro; contas antigas podem ficar sem).
ALTER TABLE users ADD COLUMN email TEXT;
CREATE UNIQUE INDEX users_email_lower ON users (lower(email)) WHERE email IS NOT NULL;

-- Convite único: preenchido = só serve para este e-mail (1 uso, com expires_at).
ALTER TABLE invites ADD COLUMN email TEXT;

CREATE TABLE password_resets (
    token_hash BYTEA PRIMARY KEY,
    user_id    BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at BIGINT NOT NULL,
    expires_at BIGINT NOT NULL
);
CREATE INDEX password_resets_user ON password_resets (user_id);
