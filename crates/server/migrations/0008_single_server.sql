-- Servidor único: some tudo que era de vários servidores.
-- Convites passam a ser só de conta (sem tipo nem servidor); cargo de servidor = cargo global.
DELETE FROM invites WHERE kind = 'guild';
ALTER TABLE invites DROP COLUMN guild_id, DROP COLUMN kind;
ALTER TABLE guild_members DROP COLUMN role;
-- No máximo um servidor.
CREATE UNIQUE INDEX guilds_single ON guilds ((true));
