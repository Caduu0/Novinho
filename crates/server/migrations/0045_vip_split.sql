-- A permissão VIP virou uma para cada coisa: quem tinha "vip_appearance" recebe todas.
UPDATE roles SET perms = array_remove(perms, 'vip_appearance') || ARRAY['vip_themes','vip_colors','vip_corners','vip_font','vip_frame','vip_sounds']::text[]
 WHERE 'vip_appearance' = ANY(perms);
UPDATE base_roles SET perms = array_remove(perms, 'vip_appearance') || ARRAY['vip_themes','vip_colors','vip_corners','vip_font','vip_frame','vip_sounds']::text[]
 WHERE perms IS NOT NULL AND 'vip_appearance' = ANY(perms);
