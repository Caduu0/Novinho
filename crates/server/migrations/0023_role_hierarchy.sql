-- Hierarquia de cargos: a ordem na aba Cargos define quem manda em quem (position menor = mais alto).
-- Dono fica sempre em 0 e Membro sempre por último (1000000). Admin e cargos novos ficam entre eles.
ALTER TABLE base_roles ADD COLUMN position INT NOT NULL DEFAULT 1000000;
ALTER TABLE base_roles ADD COLUMN separate BOOLEAN NOT NULL DEFAULT TRUE;
ALTER TABLE base_roles ADD COLUMN mentionable BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE roles ADD COLUMN position INT NOT NULL DEFAULT 1000;
ALTER TABLE roles ADD COLUMN separate BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE roles ADD COLUMN mentionable BOOLEAN NOT NULL DEFAULT FALSE;

UPDATE base_roles SET position = 0 WHERE role = 'owner';
UPDATE base_roles SET position = 1 WHERE role = 'admin';
UPDATE base_roles SET position = 1000000 WHERE role = 'member';
-- Cargos que já existem ficam entre Admin e Membro, na ordem em que foram criados.
UPDATE roles r SET position = x.n + 1
  FROM (SELECT id, row_number() OVER (ORDER BY created_at, id) AS n FROM roles) x
 WHERE r.id = x.id;
