-- Convites usados antes do histórico (0042) ficaram sem "quem usou". Recupera pelos Logs antigos
-- e, onde o log não ajuda, pelo e-mail do convite único. Só acrescenta linhas; nada é apagado.
INSERT INTO invite_uses (code, user_id, username, used_at)
SELECT a.target, a.actor_id, a.actor_name, a.ts
  FROM audit_log a
  JOIN invites i ON i.code = a.target
 WHERE a.action = 'invite_use' AND a.actor_id IS NOT NULL
ON CONFLICT DO NOTHING;

INSERT INTO invite_uses (code, user_id, username, used_at)
SELECT i.code, u.id, u.username, u.created_at
  FROM invites i
  JOIN users u ON lower(u.email) = lower(i.email)
 WHERE i.email IS NOT NULL
   AND i.uses_left < coalesce(i.max_uses, 1)
   AND NOT EXISTS (SELECT 1 FROM invite_uses x WHERE x.code = i.code)
ON CONFLICT DO NOTHING;
