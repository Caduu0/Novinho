-- Dono supremo: a primeira conta cadastrada. Intocável por outros donos; mexe em todos.
-- Os ids são longos (snowflake), então a conta é marcada aqui, uma vez, pela data de criação.
ALTER TABLE users ADD COLUMN supreme BOOLEAN NOT NULL DEFAULT FALSE;
UPDATE users SET supreme = TRUE
 WHERE id = (SELECT id FROM users ORDER BY created_at, id LIMIT 1);
CREATE UNIQUE INDEX users_one_supreme ON users (supreme) WHERE supreme;
-- Ícone ao lado do nome do Dono supremo (vazio = oculto) e onde ele fica.
ALTER TABLE users ADD COLUMN crown_icon TEXT NOT NULL DEFAULT 'crown';
ALTER TABLE users ADD COLUMN crown_pos TEXT NOT NULL DEFAULT 'after';
