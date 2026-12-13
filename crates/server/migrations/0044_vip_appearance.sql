-- Nova permissão "Aparência VIP": o admin a recebe mesmo com permissões personalizadas.
UPDATE base_roles SET perms = array_append(perms, 'vip_appearance')
 WHERE role = 'admin' AND perms IS NOT NULL AND NOT ('vip_appearance' = ANY(perms));
