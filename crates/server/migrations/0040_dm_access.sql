-- Mensagem direta por pessoa: 0 segue o cargo, 1 liberada, 2 bloqueada.
ALTER TABLE users ADD COLUMN dm_access SMALLINT NOT NULL DEFAULT 0;
