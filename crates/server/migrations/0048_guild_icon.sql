-- Foto do servidor (só existe um servidor). `icon_at` = quando mudou (0 = sem foto); serve para o app descartar o cache.
ALTER TABLE guilds ADD COLUMN icon_img BYTEA;
ALTER TABLE guilds ADD COLUMN icon_at BIGINT NOT NULL DEFAULT 0;
