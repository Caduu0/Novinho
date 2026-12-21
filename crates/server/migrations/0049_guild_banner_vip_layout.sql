-- Capa do servidor (aparece no topo da coluna de canais). `banner_at` = quando mudou (0 = sem capa).
ALTER TABLE guilds ADD COLUMN banner_img BYTEA;
ALTER TABLE guilds ADD COLUMN banner_at BIGINT NOT NULL DEFAULT 0;
-- VIP "Layout" (mensagens, densidade, tamanho da fonte e da interface): quem já tinha "Cantos" ganha junto.
UPDATE roles SET perms = perms || ARRAY['vip_layout']::text[]
  WHERE 'vip_corners' = ANY(perms) AND NOT ('vip_layout' = ANY(perms));
UPDATE base_roles SET perms = perms || ARRAY['vip_layout']::text[]
  WHERE 'vip_corners' = ANY(perms) AND NOT ('vip_layout' = ANY(perms));
