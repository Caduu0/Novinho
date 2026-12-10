-- Cor livre da moldura e formato da foto (todos veem).
ALTER TABLE user_looks ADD COLUMN frame_color TEXT NOT NULL DEFAULT '';
ALTER TABLE user_looks ADD COLUMN square BOOLEAN NOT NULL DEFAULT FALSE;
