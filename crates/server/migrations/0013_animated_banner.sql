-- Nova permissão "Banner animado" (GIF no perfil): o admin a recebe mesmo com permissões personalizadas.
UPDATE base_roles SET perms = array_append(perms, 'animated_banner')
 WHERE role = 'admin' AND perms IS NOT NULL AND NOT ('animated_banner' = ANY(perms));
