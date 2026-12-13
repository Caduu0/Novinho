-- Quantos prints de cada pedido saíram quando o lote foi concluído, para a aba mostrar "Print removido".
ALTER TABLE improvements ADD COLUMN removed_prints INT NOT NULL DEFAULT 0;

-- Lotes antigos: conta pelo que ainda está na Lixeira (quem saiu na hora em que o lote foi concluído).
-- Sem `print_of` (antes da 0035), vai para o pedido mais próximo criado antes do print.
UPDATE improvements i SET removed_prints = y.n
FROM (
    SELECT x.id, count(*)::int AS n
    FROM (
        SELECT (
            SELECT i2.id FROM improvements i2
            WHERE i2.sent_at IS NOT NULL AND abs(m.trashed_at - i2.sent_at) <= 2000
              AND (i2.id = m.print_of OR (m.print_of IS NULL AND i2.created_at <= m.created_at + 1000))
            ORDER BY i2.created_at DESC, i2.id DESC LIMIT 1
        ) AS id
        FROM media m
        WHERE m.kind = 'print' AND m.origin = 'Print de melhoria' AND m.trashed_at IS NOT NULL
    ) x
    WHERE x.id IS NOT NULL
    GROUP BY x.id
) y
WHERE i.id = y.id;
