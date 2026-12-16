ALTER TABLE rustup_package_file ADD COLUMN selected BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE rustup_channel_pointer ADD COLUMN scope_kind INTEGER NOT NULL DEFAULT 0;
ALTER TABLE rustup_channel_pointer ADD COLUMN scope_file_count BIGINT NOT NULL DEFAULT 0;
