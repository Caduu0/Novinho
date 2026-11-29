-- Lugares (IPs) de onde cada conta já entrou: serve para avisar de uma entrada num lugar novo.
CREATE TABLE IF NOT EXISTS login_places (
    user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    ip TEXT NOT NULL,
    first_seen BIGINT NOT NULL,
    PRIMARY KEY (user_id, ip)
);
-- Quem já tinha entrado antes não pode receber aviso na primeira vez: o primeiro IP novo grava como conhecido.
