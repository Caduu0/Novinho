-- Código de verificação enviado por e-mail na 2ª etapa do login (só o hash; vale poucos minutos).
ALTER TABLE mfa_tickets ADD COLUMN email_code_hash BYTEA;
ALTER TABLE mfa_tickets ADD COLUMN email_code_expires BIGINT NOT NULL DEFAULT 0;
