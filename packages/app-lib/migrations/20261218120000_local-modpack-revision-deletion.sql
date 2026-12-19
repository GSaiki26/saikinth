ALTER TABLE local_modpacks ADD COLUMN next_revision INTEGER NOT NULL DEFAULT 1;
ALTER TABLE local_modpacks ADD COLUMN last_selection TEXT NULL;

UPDATE local_modpacks SET next_revision = latest_revision + 1;
