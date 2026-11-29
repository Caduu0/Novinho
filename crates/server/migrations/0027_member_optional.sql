-- Membro deixa de ser obrigatorio: vira uma marcacao (role_id 3 em user_roles) como Dono e Admin.
-- Todo mundo que existe hoje continua Membro; contas novas ganham a marcacao ao se cadastrar.
INSERT INTO user_roles (user_id, role_id) SELECT id, 3 FROM users ON CONFLICT DO NOTHING;
-- Garante tambem as marcacoes de Dono e Admin (a 1a conta do servidor nao tinha a do Dono).
INSERT INTO user_roles (user_id, role_id) SELECT id, CASE role WHEN 'owner' THEN 1 ELSE 2 END FROM users WHERE role IN ('owner', 'admin') ON CONFLICT DO NOTHING;
