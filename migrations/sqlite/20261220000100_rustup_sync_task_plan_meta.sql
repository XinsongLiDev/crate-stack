ALTER TABLE rustup_sync_task ADD COLUMN preserve_selected BOOLEAN NOT NULL DEFAULT 0;
ALTER TABLE rustup_sync_task ADD COLUMN scope_file_ids TEXT;
ALTER TABLE rustup_sync_task ADD COLUMN skip_file_ids TEXT;
