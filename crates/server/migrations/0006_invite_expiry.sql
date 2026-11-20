-- Convite de servidor expira (7 dias por padrão). NULL = não expira (convites de conta e antigos).
ALTER TABLE invites ADD COLUMN expires_at BIGINT;
