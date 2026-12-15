ALTER TABLE environments ADD COLUMN overview TEXT;
ALTER TABLE environments ADD COLUMN overview_at INTEGER;
ALTER TABLE environments ADD COLUMN overview_failed INTEGER NOT NULL DEFAULT 0;
