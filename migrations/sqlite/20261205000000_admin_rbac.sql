-- 管理端角色表：角色 = 访问级别 + 权限集合，内置角色不可删除
CREATE TABLE IF NOT EXISTS admin_role (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    code TEXT NOT NULL,
    name TEXT NOT NULL,
    description TEXT,
    level INTEGER NOT NULL,
    permissions_json TEXT NOT NULL,
    builtin INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS uk_admin_role_code ON admin_role (code);

-- 管理端用户表：口令以 Argon2id 摘要保存，角色按 code 引用 admin_role
CREATE TABLE IF NOT EXISTS admin_user (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    username TEXT NOT NULL,
    password_hash TEXT NOT NULL,
    display_name TEXT,
    role_code TEXT NOT NULL,
    enabled INTEGER NOT NULL,
    description TEXT,
    last_login_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS uk_admin_user_username ON admin_user (username);
CREATE INDEX IF NOT EXISTS idx_admin_user_role ON admin_user (role_code);
