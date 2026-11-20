-- Nome, cor e permissões editáveis dos cargos base (dono, admin, membro).
-- perms NULL = permissões padrão do cargo. hidden = cargo excluído (só o admin pode ser).
CREATE TABLE base_roles (
    role   TEXT PRIMARY KEY,
    name   TEXT NOT NULL,
    color  TEXT NOT NULL,
    perms  TEXT[],
    hidden BOOLEAN NOT NULL DEFAULT FALSE
);
INSERT INTO base_roles (role, name, color) VALUES
    ('owner', 'Dono', '#f0b232'),
    ('admin', 'Admin', '#8b5cf6'),
    ('member', 'Membro', '#94a3b8');
