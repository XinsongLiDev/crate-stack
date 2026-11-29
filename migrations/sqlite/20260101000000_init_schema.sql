-- 初始表结构（SQLite）：19 张表与 60 条索引。
-- 由 docs/architecture/data-model.md 机械生成，禁止手改；变更必须先改文档再新增迁移。
-- 与 migrations/20260101000000_init_schema.sql 版本号必须一致，方言差异见 docs/architecture/database.md。

-- 制品元数据表
CREATE TABLE IF NOT EXISTS artifact (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind INTEGER NOT NULL,
    source INTEGER NOT NULL,
    package_name TEXT,
    package_version TEXT,
    file_name TEXT NOT NULL,
    storage_path TEXT NOT NULL,
    size_bytes BIGINT NOT NULL,
    sha256 TEXT NOT NULL,
    content_type TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS uk_artifact_kind_sha256 ON artifact (kind, sha256);
CREATE INDEX IF NOT EXISTS idx_artifact_kind_name ON artifact (kind, package_name);
CREATE INDEX IF NOT EXISTS idx_artifact_kind_version ON artifact (kind, package_version);
CREATE INDEX IF NOT EXISTS idx_artifact_file_name ON artifact (file_name);
CREATE INDEX IF NOT EXISTS idx_artifact_sha256 ON artifact (sha256);
CREATE INDEX IF NOT EXISTS idx_artifact_storage_path ON artifact (storage_path);
CREATE INDEX IF NOT EXISTS idx_artifact_created_at ON artifact (created_at);

-- Cargo crate owner 关系表
CREATE TABLE IF NOT EXISTS cargo_crate_owner (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    registry_code TEXT NOT NULL,
    crate_name TEXT NOT NULL,
    cargo_user_id BIGINT,
    owner_login TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS uk_cargo_owner_registry_crate_login ON cargo_crate_owner (registry_code, crate_name, owner_login);
CREATE INDEX IF NOT EXISTS idx_cargo_owner_user_id ON cargo_crate_owner (cargo_user_id);
CREATE INDEX IF NOT EXISTS idx_cargo_owner_registry_crate ON cargo_crate_owner (registry_code, crate_name);

-- Cargo registry 用户表
CREATE TABLE IF NOT EXISTS cargo_user (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    username TEXT NOT NULL,
    token TEXT NOT NULL,
    enabled INTEGER NOT NULL,
    description TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    last_used_at TEXT
);
CREATE UNIQUE INDEX IF NOT EXISTS uk_cargo_user_username ON cargo_user (username);
CREATE UNIQUE INDEX IF NOT EXISTS uk_cargo_user_token ON cargo_user (token);
CREATE INDEX IF NOT EXISTS idx_cargo_user_enabled ON cargo_user (enabled);
CREATE INDEX IF NOT EXISTS idx_cargo_user_created_at ON cargo_user (created_at);

-- Cargo registry crate 版本表
CREATE TABLE IF NOT EXISTS crate_version (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    registry_code TEXT NOT NULL,
    crate_name TEXT NOT NULL,
    crate_display_name TEXT,
    crate_version TEXT NOT NULL,
    semver_key TEXT,
    dependencies_json TEXT NOT NULL,
    features_json TEXT NOT NULL,
    features2_json TEXT,
    links TEXT,
    rust_version TEXT,
    description TEXT,
    yanked INTEGER NOT NULL,
    size_bytes BIGINT NOT NULL,
    sha256 TEXT NOT NULL,
    file_name TEXT NOT NULL,
    storage_path TEXT NOT NULL,
    source INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS uk_crate_version_registry_name_semver ON crate_version (registry_code, crate_name, semver_key);
CREATE INDEX IF NOT EXISTS idx_crate_version_name ON crate_version (crate_name);
CREATE INDEX IF NOT EXISTS idx_crate_version_registry_name ON crate_version (registry_code, crate_name);
CREATE INDEX IF NOT EXISTS idx_crate_version_sha256 ON crate_version (sha256);
CREATE INDEX IF NOT EXISTS idx_crate_version_storage_path ON crate_version (storage_path);
CREATE INDEX IF NOT EXISTS idx_crate_version_updated_at ON crate_version (updated_at);

-- 后台任务表
CREATE TABLE IF NOT EXISTS job (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    type INTEGER NOT NULL,
    status INTEGER NOT NULL,
    title TEXT NOT NULL,
    progress INTEGER NOT NULL,
    request_json TEXT,
    result_json TEXT,
    error_message TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_job_status_created_at ON job (status, created_at);
CREATE INDEX IF NOT EXISTS idx_job_type_created_at ON job (type, created_at);

-- 本地扫描全局租约表
CREATE TABLE IF NOT EXISTS local_scan_lease (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    lock_name TEXT NOT NULL,
    owner_token TEXT,
    expires_at BIGINT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS uk_local_scan_lease_name ON local_scan_lease (lock_name);

-- 代理缓存条目元数据表
CREATE TABLE IF NOT EXISTS proxy_cache_entry (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    namespace INTEGER NOT NULL,
    repository_code TEXT NOT NULL,
    cache_key TEXT NOT NULL,
    storage_path TEXT NOT NULL,
    size_bytes BIGINT NOT NULL,
    sha256 TEXT NOT NULL,
    content_type TEXT,
    upstream_etag TEXT,
    upstream_last_modified TEXT,
    source_fingerprint TEXT,
    source_proxy_repository_id BIGINT,
    source_proxy_code TEXT,
    source_upstream_root TEXT,
    state INTEGER NOT NULL,
    verified INTEGER NOT NULL,
    domain_registered INTEGER NOT NULL,
    file_modified_at BIGINT NOT NULL,
    fetched_at BIGINT NOT NULL,
    last_validated_at BIGINT NOT NULL,
    last_access_at BIGINT NOT NULL,
    expires_at BIGINT NOT NULL,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS uk_proxy_cache_entry_key ON proxy_cache_entry (namespace, repository_code, cache_key);
CREATE INDEX IF NOT EXISTS idx_proxy_cache_entry_state ON proxy_cache_entry (state);
CREATE INDEX IF NOT EXISTS idx_proxy_cache_entry_expires ON proxy_cache_entry (expires_at);
CREATE INDEX IF NOT EXISTS idx_proxy_cache_entry_access ON proxy_cache_entry (last_access_at);
CREATE INDEX IF NOT EXISTS idx_proxy_cache_entry_registered ON proxy_cache_entry (domain_registered);
CREATE INDEX IF NOT EXISTS idx_proxy_cache_entry_proxy ON proxy_cache_entry (source_proxy_repository_id);

-- 代理仓库表
CREATE TABLE IF NOT EXISTS proxy_repository (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    code TEXT NOT NULL,
    name TEXT NOT NULL,
    protocol_type INTEGER NOT NULL,
    upstream_base_url TEXT,
    cargo_index_url TEXT,
    cargo_crates_url TEXT,
    rustup_dist_url TEXT,
    rustup_update_url TEXT,
    enabled INTEGER NOT NULL,
    connect_timeout_ms INTEGER,
    read_timeout_ms INTEGER,
    response_timeout_ms INTEGER,
    download_idle_timeout_ms INTEGER,
    download_total_timeout_ms INTEGER,
    retry_count INTEGER,
    retry_backoff_ms INTEGER,
    max_redirects INTEGER,
    max_concurrent_downloads INTEGER,
    http_proxy_url TEXT,
    tls_verify INTEGER,
    user_agent TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS uk_proxy_repository_code ON proxy_repository (code);
CREATE INDEX IF NOT EXISTS idx_proxy_repository_protocol_enabled ON proxy_repository (protocol_type, enabled);

-- 仓库配置表
CREATE TABLE IF NOT EXISTS repository (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    code TEXT NOT NULL,
    name TEXT NOT NULL,
    kind INTEGER NOT NULL,
    description TEXT,
    enabled INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS uk_repository_code ON repository (code);

-- 本地仓库代理绑定表
CREATE TABLE IF NOT EXISTS repository_proxy_binding (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    repository_id BIGINT NOT NULL,
    proxy_repository_id BIGINT NOT NULL,
    priority INTEGER NOT NULL,
    failover_policy TEXT NOT NULL,
    enabled INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS uk_repository_proxy_binding_pair ON repository_proxy_binding (repository_id, proxy_repository_id);
CREATE INDEX IF NOT EXISTS idx_repository_proxy_binding_priority ON repository_proxy_binding (repository_id, priority);

-- rustup 内网 channel 指针表
CREATE TABLE IF NOT EXISTS rustup_channel_pointer (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    channel TEXT NOT NULL,
    version TEXT NOT NULL,
    snapshot_id BIGINT NOT NULL,
    status INTEGER NOT NULL,
    manifest_path TEXT,
    description TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS uk_rustup_channel_pointer_channel ON rustup_channel_pointer (channel);
CREATE INDEX IF NOT EXISTS idx_rustup_channel_pointer_version ON rustup_channel_pointer (version);

-- rustup 快照包文件表
CREATE TABLE IF NOT EXISTS rustup_package_file (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    snapshot_id BIGINT NOT NULL,
    package_name TEXT NOT NULL,
    component_kind TEXT NOT NULL,
    host_triple TEXT,
    target_triple TEXT,
    file_name TEXT NOT NULL,
    upstream_url TEXT NOT NULL,
    storage_path TEXT,
    sha256 TEXT,
    size_bytes BIGINT NOT NULL,
    available INTEGER NOT NULL,
    status INTEGER NOT NULL,
    retry_count INTEGER NOT NULL,
    error_message TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS uk_rustup_package_file_snapshot_url ON rustup_package_file (snapshot_id, upstream_url);
CREATE INDEX IF NOT EXISTS idx_rustup_package_file_snapshot_package ON rustup_package_file (snapshot_id, package_name);
CREATE INDEX IF NOT EXISTS idx_rustup_package_file_snapshot_status ON rustup_package_file (snapshot_id, status);
CREATE INDEX IF NOT EXISTS idx_rustup_package_file_snapshot_host_target ON rustup_package_file (snapshot_id, host_triple, target_triple);
CREATE INDEX IF NOT EXISTS idx_rustup_package_file_host_target ON rustup_package_file (host_triple, target_triple);
CREATE INDEX IF NOT EXISTS idx_rustup_package_file_storage_path ON rustup_package_file (storage_path);

-- rustup 官方发布版本目录表
CREATE TABLE IF NOT EXISTS rustup_release_version (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    version TEXT NOT NULL,
    channel TEXT NOT NULL,
    release_date TEXT,
    announcement_url TEXT,
    manifest_path TEXT NOT NULL,
    available INTEGER NOT NULL,
    source TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS uk_rustup_release_version ON rustup_release_version (version);
CREATE INDEX IF NOT EXISTS idx_rustup_release_date ON rustup_release_version (release_date);
CREATE INDEX IF NOT EXISTS idx_rustup_release_available ON rustup_release_version (available, release_date);

-- rustup 工具链版本快照表
CREATE TABLE IF NOT EXISTS rustup_snapshot (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    requested_version TEXT,
    version TEXT NOT NULL,
    version_key TEXT,
    channel TEXT NOT NULL,
    release_date TEXT,
    sync_mode INTEGER NOT NULL,
    status INTEGER NOT NULL,
    release_status INTEGER,
    promoted_channel TEXT,
    total_files BIGINT NOT NULL,
    downloaded_files BIGINT NOT NULL,
    failed_files BIGINT NOT NULL,
    total_bytes BIGINT NOT NULL,
    downloaded_bytes BIGINT NOT NULL,
    manifest_path TEXT,
    error_message TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS uk_rustup_snapshot_version_key ON rustup_snapshot (version_key);
CREATE INDEX IF NOT EXISTS idx_rustup_snapshot_version ON rustup_snapshot (version);
CREATE INDEX IF NOT EXISTS idx_rustup_snapshot_status_created_at ON rustup_snapshot (status, created_at);

-- rustup 同步任务表
CREATE TABLE IF NOT EXISTS rustup_sync_task (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    job_id BIGINT,
    jobrunr_job_id TEXT,
    snapshot_id BIGINT,
    requested_version TEXT NOT NULL,
    resolved_version TEXT,
    sync_mode INTEGER NOT NULL,
    include_rustup INTEGER NOT NULL,
    status INTEGER NOT NULL,
    phase INTEGER NOT NULL,
    proxy_selection_mode INTEGER NOT NULL,
    host_triples_json TEXT,
    target_triples_json TEXT,
    components_json TEXT,
    total_files BIGINT NOT NULL,
    finished_files BIGINT NOT NULL,
    failed_files BIGINT NOT NULL,
    skipped_files BIGINT NOT NULL,
    total_bytes BIGINT NOT NULL,
    downloaded_bytes BIGINT NOT NULL,
    pause_requested INTEGER NOT NULL,
    stop_requested INTEGER NOT NULL,
    error_message TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_rustup_sync_task_status_created ON rustup_sync_task (status, created_at);
CREATE INDEX IF NOT EXISTS idx_rustup_sync_task_snapshot ON rustup_sync_task (snapshot_id);

-- rustup 文件级同步任务表
CREATE TABLE IF NOT EXISTS rustup_sync_task_file (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id BIGINT NOT NULL,
    snapshot_id BIGINT NOT NULL,
    rustup_package_file_id BIGINT NOT NULL,
    run_token TEXT,
    status INTEGER NOT NULL,
    upstream_url TEXT NOT NULL,
    cache_path TEXT NOT NULL,
    temp_path TEXT,
    expected_sha256 TEXT,
    expected_size_bytes BIGINT NOT NULL,
    downloaded_bytes BIGINT NOT NULL,
    etag TEXT,
    last_modified TEXT,
    accept_ranges INTEGER,
    retry_count INTEGER NOT NULL,
    last_proxy_repository_id BIGINT,
    last_error TEXT,
    locked_by TEXT,
    lock_until TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS uk_rustup_sync_task_file_package ON rustup_sync_task_file (task_id, rustup_package_file_id);
CREATE INDEX IF NOT EXISTS idx_rustup_sync_task_file_status ON rustup_sync_task_file (task_id, status);
CREATE INDEX IF NOT EXISTS idx_rustup_sync_task_file_cache ON rustup_sync_task_file (cache_path);

-- rustup 同步任务代理快照表
CREATE TABLE IF NOT EXISTS rustup_sync_task_proxy (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id BIGINT NOT NULL,
    proxy_repository_id BIGINT,
    proxy_code TEXT,
    priority INTEGER NOT NULL,
    rustup_dist_url TEXT NOT NULL,
    connect_timeout_ms INTEGER,
    read_timeout_ms INTEGER,
    response_timeout_ms INTEGER,
    download_idle_timeout_ms INTEGER,
    download_total_timeout_ms INTEGER,
    retry_count INTEGER,
    retry_backoff_ms INTEGER,
    max_redirects INTEGER,
    max_concurrent_downloads INTEGER,
    http_proxy_url TEXT,
    tls_verify INTEGER,
    user_agent TEXT,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_rustup_sync_task_proxy_task ON rustup_sync_task_proxy (task_id, priority);

-- rustup host target 矩阵表
CREATE TABLE IF NOT EXISTS rustup_target_matrix (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    snapshot_id BIGINT NOT NULL,
    host_triple TEXT NOT NULL,
    target_triple TEXT NOT NULL,
    component_name TEXT NOT NULL,
    component_kind TEXT NOT NULL,
    available INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS uk_rustup_target_matrix_snapshot_host_target_component ON rustup_target_matrix (snapshot_id, host_triple, target_triple, component_name);
CREATE INDEX IF NOT EXISTS idx_rustup_target_matrix_snapshot ON rustup_target_matrix (snapshot_id);
CREATE INDEX IF NOT EXISTS idx_rustup_target_matrix_snapshot_host ON rustup_target_matrix (snapshot_id, host_triple);
CREATE INDEX IF NOT EXISTS idx_rustup_target_matrix_snapshot_target ON rustup_target_matrix (snapshot_id, target_triple);
CREATE INDEX IF NOT EXISTS idx_rustup_target_matrix_snapshot_component ON rustup_target_matrix (snapshot_id, component_name);

-- SHA-256 mtime 缓存表
CREATE TABLE IF NOT EXISTS sha256_mtime_cache (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    file_path TEXT NOT NULL,
    mtime BIGINT NOT NULL,
    size_bytes BIGINT NOT NULL,
    sha256 TEXT NOT NULL,
    last_accessed_at BIGINT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS uk_sha256_cache_path ON sha256_mtime_cache (file_path);
