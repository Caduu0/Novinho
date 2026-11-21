-- Foto e banner de perfil (imagem já reduzida pelo app).
ALTER TABLE users ADD COLUMN avatar_img BYTEA;
ALTER TABLE users ADD COLUMN banner_img BYTEA;

-- Acesso restrito a canais e categorias: sem linhas = todo mundo vê e entra.
-- Com linhas, só entram as pessoas ou cargos listados (dono e quem gerencia canais sempre entram).
CREATE TABLE channel_access (
    target_kind  TEXT   NOT NULL CHECK (target_kind IN ('channel', 'category')),
    target_id    BIGINT NOT NULL,
    subject_kind TEXT   NOT NULL CHECK (subject_kind IN ('role', 'user')),
    subject_id   BIGINT NOT NULL,
    PRIMARY KEY (target_kind, target_id, subject_kind, subject_id)
);

-- Nova permissão "Gerenciar mensagens": o admin a recebe mesmo com permissões personalizadas.
UPDATE base_roles SET perms = array_append(perms, 'manage_messages')
 WHERE role = 'admin' AND perms IS NOT NULL AND NOT ('manage_messages' = ANY(perms));
