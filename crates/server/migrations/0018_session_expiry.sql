-- Manter logado: cada sessão pode ter validade. Nulo = sem validade (sessões antigas).
ALTER TABLE sessions ADD COLUMN expires_at BIGINT;
