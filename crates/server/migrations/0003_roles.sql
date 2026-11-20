-- Cargos globais: owner (dono) > admin > member.
ALTER TABLE users ADD COLUMN role TEXT NOT NULL DEFAULT 'member' CHECK (role IN ('owner', 'admin', 'member'));
-- Admins existentes: o mais antigo vira dono, os demais continuam admin.
UPDATE users SET role = 'admin' WHERE is_admin;
UPDATE users SET role = 'owner'
 WHERE id = (SELECT min(id) FROM users WHERE is_admin);
ALTER TABLE users DROP COLUMN is_admin;

-- Remover uma conta não apaga o histórico: o autor vira "removido".
ALTER TABLE messages ALTER COLUMN author_id DROP NOT NULL;
ALTER TABLE messages DROP CONSTRAINT messages_author_id_fkey;
ALTER TABLE messages ADD CONSTRAINT messages_author_id_fkey
    FOREIGN KEY (author_id) REFERENCES users(id) ON DELETE SET NULL;
