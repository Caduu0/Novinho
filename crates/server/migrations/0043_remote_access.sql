-- Acesso remoto: só quem o dono liberar (o dono sempre pode).
ALTER TABLE users ADD COLUMN remote_access BOOLEAN NOT NULL DEFAULT false;
