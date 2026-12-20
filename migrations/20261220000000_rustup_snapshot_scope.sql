CREATE TABLE rustup_snapshot_scope (
    snapshot_id BIGINT PRIMARY KEY,
    sync_mode INTEGER NOT NULL DEFAULT 3,
    host_triples TEXT NOT NULL DEFAULT '[]',
    target_triples TEXT NOT NULL DEFAULT '[]',
    components TEXT NOT NULL DEFAULT '[]',
    include_rustup BOOLEAN NOT NULL DEFAULT FALSE,
    last_task_id BIGINT,
    scope_updated_at TIMESTAMP WITH TIME ZONE NOT NULL DEFAULT CURRENT_TIMESTAMP
);
INSERT INTO rustup_snapshot_scope (snapshot_id, sync_mode, host_triples, target_triples, components, include_rustup, last_task_id, scope_updated_at)
SELECT s.id,
       CASE WHEN EXISTS (SELECT 1 FROM rustup_package_file f WHERE f.snapshot_id = s.id AND f.selected = TRUE) THEN 2 ELSE 3 END,
       COALESCE((SELECT json_agg(DISTINCT f.host_triple)::text FROM rustup_package_file f WHERE f.snapshot_id = s.id AND f.selected = TRUE AND f.host_triple IS NOT NULL AND f.host_triple <> ''), '[]'),
       COALESCE((SELECT json_agg(DISTINCT f.target_triple)::text FROM rustup_package_file f WHERE f.snapshot_id = s.id AND f.selected = TRUE AND f.target_triple IS NOT NULL AND f.target_triple <> ''), '[]'),
       COALESCE((SELECT json_agg(DISTINCT f.package_name)::text FROM rustup_package_file f WHERE f.snapshot_id = s.id AND f.selected = TRUE AND f.package_name <> ''), '[]'),
       FALSE, NULL, CURRENT_TIMESTAMP
FROM rustup_snapshot s;