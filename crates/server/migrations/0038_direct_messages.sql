-- Mensagem direta: um canal escondido por dupla (reaproveita mensagens, anexos e reações).
CREATE TABLE dm_threads (
    channel_id BIGINT PRIMARY KEY REFERENCES channels(id) ON DELETE CASCADE,
    user_a     BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    user_b     BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    -- quem abriu: enquanto não há mensagem, a conversa só aparece para essa pessoa
    opened_by  BIGINT NOT NULL,
    -- quando um administrador zerou (os dois veem o aviso)
    reset_at   BIGINT,
    UNIQUE (user_a, user_b),
    CHECK (user_a < user_b)
);

CREATE TABLE dm_blocks (
    blocker BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    blocked BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    PRIMARY KEY (blocker, blocked)
);

-- cada pessoa fixa no máximo uma conversa
CREATE TABLE dm_pins (
    user_id  BIGINT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    other_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE
);

-- Conta apagada: as conversas diretas dela somem de vez, inclusive da Galeria e da Lixeira.
CREATE FUNCTION drop_user_dms() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM media WHERE channel_id IN (SELECT channel_id FROM dm_threads WHERE user_a = OLD.id OR user_b = OLD.id);
    DELETE FROM channels WHERE id IN (SELECT channel_id FROM dm_threads WHERE user_a = OLD.id OR user_b = OLD.id);
    RETURN OLD;
END $$;
CREATE TRIGGER users_dms_delete BEFORE DELETE ON users
    FOR EACH ROW EXECUTE FUNCTION drop_user_dms();
