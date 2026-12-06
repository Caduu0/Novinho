-- Convite temporário: a conta criada por ele vive só algumas horas (contadas da criação da conta).
ALTER TABLE invites ADD COLUMN account_hours INT;
ALTER TABLE users ADD COLUMN expires_at BIGINT;
CREATE INDEX users_expires_at ON users (expires_at) WHERE expires_at IS NOT NULL;
