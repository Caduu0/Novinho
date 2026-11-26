-- Anexos do chat, Galeria e Lixeira.
-- `media` guarda os anexos do chat (vivos com `trashed_at` nulo) e tudo que está na Lixeira.
-- Foto e banner em uso continuam em `users`; prints em uso, em `improvement_files`.
CREATE SEQUENCE media_trash_ids;
CREATE TABLE media (
    -- anexos do chat usam o id snowflake do app (enorme); as cópias da Lixeira, a sequência (pequena)
    id             BIGINT PRIMARY KEY DEFAULT nextval('media_trash_ids'),
    kind           TEXT   NOT NULL CHECK (kind IN ('chat', 'avatar', 'banner', 'print')),
    name           TEXT   NOT NULL,
    mime           TEXT   NOT NULL,
    data           BYTEA  NOT NULL,
    owner_id       BIGINT,
    owner_name     TEXT   NOT NULL DEFAULT '',
    origin         TEXT   NOT NULL DEFAULT '',
    message_id     BIGINT,
    channel_id     BIGINT,
    created_at     BIGINT NOT NULL,
    trashed_at     BIGINT
);
CREATE INDEX media_list_idx ON media (trashed_at, created_at DESC);
CREATE INDEX media_message_idx ON media (message_id) WHERE message_id IS NOT NULL;

-- nulo = mensagem sem anexo; verdadeiro = imagem; falso = outro arquivo
ALTER TABLE messages ADD COLUMN attach_image BOOLEAN;

ALTER TABLE users ADD COLUMN avatar_at BIGINT NOT NULL DEFAULT 0;
ALTER TABLE users ADD COLUMN banner_at BIGINT NOT NULL DEFAULT 0;

CREATE FUNCTION now_millis() RETURNS BIGINT LANGUAGE sql AS
$$ SELECT (extract(epoch FROM clock_timestamp()) * 1000)::bigint $$;

-- Tipo da imagem pelos primeiros bytes.
CREATE FUNCTION sniff_image(b BYTEA) RETURNS TEXT LANGUAGE sql IMMUTABLE AS
$$ SELECT CASE
       WHEN substring(b FROM 1 FOR 4) = '\x89504e47'::bytea THEN 'image/png'
       WHEN substring(b FROM 1 FOR 2) = '\xffd8'::bytea THEN 'image/jpeg'
       WHEN substring(b FROM 1 FOR 4) = '\x47494638'::bytea THEN 'image/gif'
       WHEN substring(b FROM 9 FOR 4) = '\x57454250'::bytea THEN 'image/webp'
       ELSE 'application/octet-stream' END $$;

-- Nada some sozinho: foto ou banner trocado, removido ou de conta excluída vai para a Lixeira.
CREATE FUNCTION keep_profile_image(k TEXT, uid BIGINT, uname TEXT, img BYTEA) RETURNS VOID LANGUAGE sql AS
$$ INSERT INTO media (kind, name, mime, data, owner_id, owner_name, origin, created_at, trashed_at)
   VALUES (k, CASE k WHEN 'avatar' THEN 'foto-de-' ELSE 'banner-de-' END || uname, sniff_image(img), img, uid, uname,
           CASE k WHEN 'avatar' THEN 'Foto de perfil' ELSE 'Banner de perfil' END, now_millis(), now_millis()) $$;

CREATE FUNCTION users_images_changed() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        IF OLD.avatar_img IS NOT NULL THEN PERFORM keep_profile_image('avatar', OLD.id, OLD.username, OLD.avatar_img); END IF;
        IF OLD.banner_img IS NOT NULL THEN PERFORM keep_profile_image('banner', OLD.id, OLD.username, OLD.banner_img); END IF;
        RETURN OLD;
    END IF;
    IF NEW.avatar_img IS DISTINCT FROM OLD.avatar_img THEN
        IF OLD.avatar_img IS NOT NULL THEN PERFORM keep_profile_image('avatar', OLD.id, OLD.username, OLD.avatar_img); END IF;
        NEW.avatar_at := now_millis();
    END IF;
    IF NEW.banner_img IS DISTINCT FROM OLD.banner_img THEN
        IF OLD.banner_img IS NOT NULL THEN PERFORM keep_profile_image('banner', OLD.id, OLD.username, OLD.banner_img); END IF;
        NEW.banner_at := now_millis();
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER users_images_update BEFORE UPDATE OF avatar_img, banner_img ON users
    FOR EACH ROW EXECUTE FUNCTION users_images_changed();
CREATE TRIGGER users_images_delete BEFORE DELETE ON users
    FOR EACH ROW EXECUTE FUNCTION users_images_changed();

-- Print removido (sozinho ou junto com o pedido).
CREATE FUNCTION keep_print() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO media (kind, name, mime, data, owner_name, origin, created_at, trashed_at)
    VALUES ('print', OLD.name, OLD.mime, OLD.data,
            COALESCE((SELECT author FROM improvements WHERE id = OLD.improvement_id), ''),
            'Print de melhoria', OLD.created_at, now_millis());
    RETURN OLD;
END $$;
CREATE TRIGGER improvement_files_delete BEFORE DELETE ON improvement_files
    FOR EACH ROW EXECUTE FUNCTION keep_print();

-- Mensagem apagada (inclusive junto com o canal ou a categoria): o anexo vai para a Lixeira.
CREATE FUNCTION trash_message_media() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    UPDATE media SET trashed_at = now_millis() WHERE message_id = OLD.id AND trashed_at IS NULL;
    RETURN OLD;
END $$;
CREATE TRIGGER messages_delete_media BEFORE DELETE ON messages
    FOR EACH ROW WHEN (OLD.attach_image IS NOT NULL) EXECUTE FUNCTION trash_message_media();

-- Excluir um pedido: os prints saem antes, enquanto ainda dá para saber de quem eram.
CREATE FUNCTION delete_prints_first() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM improvement_files WHERE improvement_id = OLD.id;
    RETURN OLD;
END $$;
CREATE TRIGGER improvements_delete_prints BEFORE DELETE ON improvements
    FOR EACH ROW EXECUTE FUNCTION delete_prints_first();
