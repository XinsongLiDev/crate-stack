//! 平台域：仓库、代理源、绑定、任务、会话与仪表盘。

pub mod admin;
pub mod artifact;
pub mod dashboard;
pub mod environment;
pub mod job;
pub mod local_scan;
pub mod proxy;
pub mod repository;
pub mod search;
pub mod seed;
pub mod sha256_cache;
pub mod storage_usage;
pub mod webhook;

pub use admin::{
    ADMIN_LOGIN_PASSWORD_MAX_BYTES, ADMIN_LOGIN_USERNAME_MAX_CHARS, AdminAuth, AdminLogin,
    AdminLoginLimiter, AdminPrincipal, AdminRoleCreateRequest, AdminRoleService,
    AdminRoleUpdateRequest, AdminRoleView, AdminSessionClaims, AdminSessionRequest,
    AdminSessionService, AdminSessionSubject, AdminSessionView, AdminUserCreateRequest,
    AdminUserCredential, AdminUserService, AdminUserUpdateRequest, AdminUserView, LoginAttempt,
    LoginAttemptStart, LoginThrottlePolicy, hash_password, validate_login_fields, verify_password,
};
pub use artifact::{ArtifactCatalogService, ArtifactDownload, ArtifactView};
pub use dashboard::{DashboardService, DashboardView};
pub use environment::{EnvironmentService, NetworkEnvironment, NetworkEnvironmentView};
pub use job::{JobQueue, JobQueueStats, JobService, JobStatus, JobTask, JobType, JobView};
pub use local_scan::{RustupImportOutcome, RustupScanDelegate, RustupScanFileType, RustupScanSink};
pub use proxy::ProxyService;
pub use repository::RepositoryService;
pub use search::SearchCache;
pub use seed::{SeedReport, ensure_builtin};
pub use sha256_cache::{Sha256MemoryCache, Sha256MtimeCache};
pub use storage_usage::{
    StorageFilesystemView, StorageUsageCache, StorageUsageEntry, StorageUsageService,
    StorageUsageView,
};
pub use webhook::{
    CreateWebhookRequest, EndpointRule, UpdateWebhookRequest, WEBHOOK_SUBSCRIPTION_TTL,
    WebhookDeliveryView, WebhookEndpointView, WebhookEvent, WebhookEventType, WebhookService,
    WebhookSubscriptionCache,
};
