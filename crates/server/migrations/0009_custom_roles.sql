-- Cargos personalizados com permissões individuais (somam ao cargo base dono/admin/membro).
CREATE TABLE roles (
    id         BIGINT PRIMARY KEY,
    name       TEXT   NOT NULL,
    color      TEXT   NOT NULL DEFAULT '#5865f2',
    perms      TEXT[] NOT NULL DEFAULT '{}',
    created_at BIGINT NOT NULL
);
CREATE UNIQUE INDEX roles_name_lower ON roles (lower(name));

CREATE TABLE user_roles (
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    role_id BIGINT NOT NULL REFERENCES roles(id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, role_id)
);

-- Conta desativada: não entra e perde as sessões, mas continua existindo.
ALTER TABLE users ADD COLUMN disabled BOOLEAN NOT NULL DEFAULT FALSE;
