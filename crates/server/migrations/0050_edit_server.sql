-- Permissão única "Editar servidor" (nome, foto e capa): troca "Renomear o servidor" e "Trocar foto do servidor".
-- Quem tinha qualquer uma das duas ganha a nova; as antigas saem dos cargos.
UPDATE roles SET perms = array_remove(array_remove(perms || ARRAY['edit_server']::text[], 'manage_server'), 'manage_server_icon')
  WHERE ('manage_server' = ANY(perms) OR 'manage_server_icon' = ANY(perms)) AND NOT ('edit_server' = ANY(perms));
UPDATE base_roles SET perms = array_remove(array_remove(perms || ARRAY['edit_server']::text[], 'manage_server'), 'manage_server_icon')
  WHERE ('manage_server' = ANY(perms) OR 'manage_server_icon' = ANY(perms)) AND NOT ('edit_server' = ANY(perms));
UPDATE roles SET perms = array_remove(array_remove(perms, 'manage_server'), 'manage_server_icon')
  WHERE 'manage_server' = ANY(perms) OR 'manage_server_icon' = ANY(perms);
UPDATE base_roles SET perms = array_remove(array_remove(perms, 'manage_server'), 'manage_server_icon')
  WHERE 'manage_server' = ANY(perms) OR 'manage_server_icon' = ANY(perms);
