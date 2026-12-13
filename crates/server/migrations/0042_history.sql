-- Histórico de convites (apagado vira marca, não some) e de quem usou cada um.
ALTER TABLE invites ADD COLUMN revoked_at BIGINT;
ALTER TABLE invites ADD COLUMN revoked_by TEXT;
CREATE TABLE invite_uses (
    code     TEXT   NOT NULL REFERENCES invites(code) ON DELETE CASCADE,
    user_id  BIGINT NOT NULL, -- sem FK: conta excluída continua no histórico
    username TEXT   NOT NULL,
    used_at  BIGINT NOT NULL,
    PRIMARY KEY (code, user_id)
);

-- Atividade da conta: última vez online e tempo somado em chamada.
ALTER TABLE users ADD COLUMN last_online BIGINT;
UPDATE users u SET last_online = (SELECT max(s.last_seen) FROM sessions s WHERE s.user_id = u.id);
ALTER TABLE users ADD COLUMN call_ms BIGINT NOT NULL DEFAULT 0;
