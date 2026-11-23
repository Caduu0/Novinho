-- Total de usos do convite (para mostrar "usados/total").
ALTER TABLE invites ADD COLUMN max_uses INT;
UPDATE invites SET max_uses = uses_left WHERE max_uses IS NULL;
