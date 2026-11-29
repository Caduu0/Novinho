-- Dispositivos conectados: cada sessão passa a ter um número próprio (para a pessoa poder encerrá-la)
-- e a lembrar de onde e quando foi usada. Sessões antigas ficam com os campos vazios até o próximo uso.
ALTER TABLE sessions ADD COLUMN id BIGSERIAL;
CREATE UNIQUE INDEX sessions_id ON sessions (id);
ALTER TABLE sessions ADD COLUMN ip TEXT;
ALTER TABLE sessions ADD COLUMN device TEXT;
ALTER TABLE sessions ADD COLUMN last_seen BIGINT;
