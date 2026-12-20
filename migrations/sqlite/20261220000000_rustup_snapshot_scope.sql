CREATE TABLE rustup_snapshot_scope (
    snapshot_id INTEGER PRIMARY KEY,
    sync_mode INTEGER NOT NULL DEFAULT 3,
    host_triples TEXT NOT NULL DEFAULT '[]',
    target_triples TEXT NOT NULL DEFAULT '[]',
    components TEXT NOT NULL DEFAULT '[]',
    include_rustup INTEGER NOT NULL DEFAULT 0,
    last_task_id INTEGER,
    scope_updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
);
INSERT INTO rustup_snapshot_scope (snapshot_id, sync_mode, host_triples, target_triples, components, include_rustup, last_task_id, scope_updated_at)
SELECT s.id,
       CASE WHEN EXISTS (SELECT 1 FROM rustup_package_file f WHERE f.snapshot_id = s.id AND f.selected = 1) THEN 2 ELSE 3 END,
       COALESCE((SELECT json_group_array(DISTINCT f.host_triple) FROM rustup_package_file f WHERE f.snapshot_id = s.id AND f.selected = 1 AND f.host_triple IS NOT NULL AND f.host_triple <> ''), '[]'),
       COALESCE((SELECT json_group_array(DISTINCT f.target_triple) FROM rustup_package_file f WHERE f.snapshot_id = s.id AND f.selected = 1 AND f.target_triple IS NOT NULL AND f.target_triple <> ''), '[]'),
       COALESCE((SELECT json_group_array(DISTINCT f.package_name) FROM rustup_package_file f WHERE f.snapshot_id = s.id AND f.selected = 1 AND f.package_name <> ''), '[]'),
       0, NULL, CURRENT_TIMESTAMP
FROM rustup_snapshot s;