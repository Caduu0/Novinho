-- Avisos importantes por e-mail: cada pessoa pode desligar (vem ligado).
ALTER TABLE users ADD COLUMN email_notify BOOLEAN NOT NULL DEFAULT TRUE;
-- Nova permissão "Plano de fundo personalizado": o admin a recebe mesmo com permissões personalizadas.
UPDATE base_roles SET perms = array_append(perms, 'custom_background')
 WHERE role = 'admin' AND perms IS NOT NULL AND NOT ('custom_background' = ANY(perms));
