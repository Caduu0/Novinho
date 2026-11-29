-- Cargo padrao do servidor: quem entra, ou fica sem nenhum cargo, recebe este (3 = Membro, o original).
ALTER TABLE guilds ADD COLUMN default_role_id BIGINT NOT NULL DEFAULT 3;
-- Dono e Membro viram cargos comuns na hierarquia: sem posicao fixa. Renumera tudo em ordem 0,1,2...
WITH all_roles AS (
  SELECT 'b:' || role AS k, position, 0 AS ord FROM base_roles
  UNION ALL SELECT 'r:' || id::text, position, id FROM roles
), ranked AS (
  SELECT k, row_number() OVER (ORDER BY position, ord, k) - 1 AS n FROM all_roles
)
UPDATE base_roles b SET position = r.n FROM ranked r WHERE r.k = 'b:' || b.role;
WITH all_roles AS (
  SELECT 'b:' || role AS k, position, 0 AS ord FROM base_roles
  UNION ALL SELECT 'r:' || id::text, position, id FROM roles
), ranked AS (
  SELECT k, row_number() OVER (ORDER BY position, ord, k) - 1 AS n FROM all_roles
)
UPDATE roles x SET position = r.n FROM ranked r WHERE r.k = 'r:' || x.id::text;
