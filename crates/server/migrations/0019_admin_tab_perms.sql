-- Abas do painel por cargo: quem já via o painel continua vendo todas as abas.
UPDATE roles SET perms = perms || ARRAY['admin_tab_overview','admin_tab_members','admin_tab_invites','admin_tab_roles','admin_tab_logs','admin_tab_channels','admin_tab_improve']::text[]
 WHERE 'admin_panel' = ANY(perms);
UPDATE base_roles SET perms = perms || ARRAY['admin_tab_overview','admin_tab_members','admin_tab_invites','admin_tab_roles','admin_tab_logs','admin_tab_channels','admin_tab_improve']::text[]
 WHERE perms IS NOT NULL AND 'admin_panel' = ANY(perms);
