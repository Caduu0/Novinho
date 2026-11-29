-- Cargos base (Dono, Admin) viram cargos como os outros: a pessoa pode ter vários.
-- Os ids 1 (Dono) e 2 (Admin) passam a poder aparecer em user_roles; users.role continua
-- guardando o MAIS ALTO dos cargos base que a pessoa tem (Membro quando não tem nenhum).
ALTER TABLE user_roles DROP CONSTRAINT user_roles_role_id_fkey;
-- Quem já era Dono ou Admin ganha a linha correspondente (nada muda na prática).
INSERT INTO user_roles (user_id, role_id)
SELECT id, CASE role WHEN 'owner' THEN 1 ELSE 2 END FROM users WHERE role IN ('owner', 'admin')
ON CONFLICT DO NOTHING;
