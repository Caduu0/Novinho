ALTER TABLE users ADD COLUMN avatar TEXT;

CREATE TABLE categories (
    id         BIGINT PRIMARY KEY,
    guild_id   BIGINT NOT NULL REFERENCES guilds(id) ON DELETE CASCADE,
    name       TEXT NOT NULL,
    position   INT NOT NULL DEFAULT 0,
    created_at BIGINT NOT NULL
);
CREATE INDEX categories_guild ON categories (guild_id, position);

ALTER TABLE channels ADD COLUMN category_id BIGINT REFERENCES categories(id) ON DELETE SET NULL;
ALTER TABLE channels ADD COLUMN position INT NOT NULL DEFAULT 0;

-- Servidores existentes: duas categorias padrão. O id reaproveita o id do canal mais
-- antigo do tipo (snowflake já único; tabelas distintas, então não colide).
INSERT INTO categories (id, guild_id, name, position, created_at)
SELECT min(c.id), c.guild_id, 'Canais de texto', 0, (extract(epoch from now()) * 1000)::bigint
FROM channels c WHERE c.kind = 'text' GROUP BY c.guild_id;
INSERT INTO categories (id, guild_id, name, position, created_at)
SELECT min(c.id), c.guild_id, 'Canais de voz', 1, (extract(epoch from now()) * 1000)::bigint
FROM channels c WHERE c.kind = 'voice' GROUP BY c.guild_id;
UPDATE channels ch SET category_id = (SELECT cat.id FROM categories cat WHERE cat.guild_id = ch.guild_id AND cat.name = 'Canais de texto') WHERE ch.kind = 'text';
UPDATE channels ch SET category_id = (SELECT cat.id FROM categories cat WHERE cat.guild_id = ch.guild_id AND cat.name = 'Canais de voz') WHERE ch.kind = 'voice';
