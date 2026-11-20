-- Admins globais do Novinho: só eles criam convites de CONTA.
ALTER TABLE users ADD COLUMN is_admin BOOLEAN NOT NULL DEFAULT FALSE;

-- 'account': cria uma conta nova (só admin emite).
-- 'guild'  : entra num servidor; só vale para quem já tem conta (qualquer membro emite).
ALTER TABLE invites ADD COLUMN kind TEXT NOT NULL DEFAULT 'guild' CHECK (kind IN ('account', 'guild'));
UPDATE invites SET kind = 'account' WHERE guild_id IS NULL;
