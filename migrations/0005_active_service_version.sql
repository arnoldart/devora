ALTER TABLE service_instances
    ADD COLUMN is_active INTEGER NOT NULL DEFAULT 0;

-- Backfill: mark one active instance per service_type (preferring running, then earliest created).
UPDATE service_instances
SET is_active = 1
WHERE id IN (
    SELECT id FROM (
        SELECT
            id,
            ROW_NUMBER() OVER (
                PARTITION BY service_type
                ORDER BY
                    CASE status WHEN 'running' THEN 0 ELSE 1 END,
                    created_at ASC,
                    id ASC
            ) AS rn
        FROM service_instances
    )
    WHERE rn = 1
);

CREATE INDEX IF NOT EXISTS idx_service_instances_type_active
    ON service_instances (service_type, is_active);
