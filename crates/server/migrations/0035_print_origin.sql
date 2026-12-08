-- De qual pedido era cada print que foi para a Lixeira, para o "Reabrir" conseguir devolver.
ALTER TABLE media ADD COLUMN print_of BIGINT;

CREATE OR REPLACE FUNCTION keep_print() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO media (kind, name, mime, data, owner_name, origin, created_at, trashed_at, print_of)
    VALUES ('print', OLD.name, OLD.mime, OLD.data,
            COALESCE((SELECT author FROM improvements WHERE id = OLD.improvement_id), ''),
            'Print de melhoria', OLD.created_at, now_millis(), OLD.improvement_id);
    RETURN OLD;
END $$;
