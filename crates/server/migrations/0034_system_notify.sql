-- Quem (dono ou com a permissão) quer receber os avisos do sistema por e-mail.
ALTER TABLE users ADD COLUMN system_notify BOOLEAN NOT NULL DEFAULT TRUE;
