-- Cor escolhida para a foto e para o banner quando a pessoa não tem imagem ('' = cor automática).
ALTER TABLE users ADD COLUMN avatar_color TEXT NOT NULL DEFAULT '';
ALTER TABLE users ADD COLUMN banner_color TEXT NOT NULL DEFAULT '';
