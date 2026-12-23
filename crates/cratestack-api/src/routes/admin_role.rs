//! 管理端角色与权限目录接口。
//!
//! 角色决定「入口访问级别 + 业务权限集合」，内置角色（super_admin / operator / viewer）
//! 由启动时同步写入，编码与级别不可修改；自定义角色可自由增删。

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use cratestack_common::{ApiResult, Permission};
use cratestack_platform::{
    AdminRoleCreateRequest, AdminRoleService, AdminRoleUpdateRequest, AdminRoleView,
};
use utoipa_axum::routes;

use crate::error::ApiError;
use crate::middleware::current_request_id;
use crate::openapi::documented::DocumentedRoutes;
use crate::openapi::responses::{ApiArray, ApiOk, ApiString};
use crate::state::AppState;

/// 组装管理端角色路由。
pub fn routes() -> DocumentedRoutes {
    DocumentedRoutes::new()
        .utoipa(routes!(list, create))
        .utoipa(routes!(detail, update, delete_role))
        .utoipa(routes!(permissions))
}

/// GET /api/admin/roles。
#[utoipa::path(
    get,
    path = "/api/admin/roles",
    operation_id = "listAdminRoles",
    tag = "管理端角色",
    summary = "列出全部角色",
    description = "按访问级别降序、编码升序返回；内置角色的 builtin 为 true，不可删除且级别不可改。",
    responses(ApiArray<AdminRoleView>)
)]
async fn list(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResult<Vec<AdminRoleView>>>, ApiError> {
    let service = service(&state)?;
    let items = service.list().await.map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        items,
        current_request_id().into_string(),
    )))
}

/// POST /api/admin/roles。
#[utoipa::path(
    post,
    path = "/api/admin/roles",
    operation_id = "createAdminRole",
    tag = "管理端角色",
    summary = "创建自定义角色",
    description = "编码 2–64 字符，仅含小写字母、数字、下划线和中划线；权限取值为权限目录中的 code。",
    request_body = AdminRoleCreateRequest,
    responses(ApiOk<AdminRoleView>)
)]
async fn create(
    State(state): State<Arc<AppState>>,
    Json(request): Json<AdminRoleCreateRequest>,
) -> Result<Json<ApiResult<AdminRoleView>>, ApiError> {
    let service = service(&state)?;
    let view = service.create(&request).await.map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// GET /api/admin/roles/{code}。
#[utoipa::path(
    get,
    path = "/api/admin/roles/{code}",
    operation_id = "getAdminRole",
    tag = "管理端角色",
    summary = "查询角色详情",
    description = "返回级别、权限编码列表与是否内置。",
    params(
        ("code" = String, Path, description = "角色编码"),
    ),
    responses(ApiOk<AdminRoleView>)
)]
async fn detail(
    State(state): State<Arc<AppState>>,
    Path(code): Path<String>,
) -> Result<Json<ApiResult<AdminRoleView>>, ApiError> {
    let service = service(&state)?;
    let view = service.get(&code).await.map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// PATCH /api/admin/roles/{code}。
#[utoipa::path(
    patch,
    path = "/api/admin/roles/{code}",
    operation_id = "updateAdminRole",
    tag = "管理端角色",
    summary = "更新角色",
    description = "permissions 为替换语义；内置角色的 level 不可修改，super_admin 的权限不可裁剪。",
    params(
        ("code" = String, Path, description = "角色编码"),
    ),
    request_body = AdminRoleUpdateRequest,
    responses(ApiOk<AdminRoleView>)
)]
async fn update(
    State(state): State<Arc<AppState>>,
    Path(code): Path<String>,
    Json(request): Json<AdminRoleUpdateRequest>,
) -> Result<Json<ApiResult<AdminRoleView>>, ApiError> {
    let service = service(&state)?;
    let view = service
        .update(&code, &request)
        .await
        .map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        view,
        current_request_id().into_string(),
    )))
}

/// DELETE /api/admin/roles/{code}。
#[utoipa::path(
    delete,
    path = "/api/admin/roles/{code}",
    operation_id = "deleteAdminRole",
    tag = "管理端角色",
    summary = "删除自定义角色",
    description = "内置角色返回 ADMIN_ROLE_BUILTIN；仍被用户引用时返回 ADMIN_ROLE_IN_USE。",
    params(
        ("code" = String, Path, description = "角色编码"),
    ),
    responses(ApiString)
)]
async fn delete_role(
    State(state): State<Arc<AppState>>,
    Path(code): Path<String>,
) -> Result<Json<ApiResult<String>>, ApiError> {
    let service = service(&state)?;
    service.delete(&code).await.map_err(ApiError::from)?;
    Ok(Json(ApiResult::ok(
        "角色已删除".to_owned(),
        current_request_id().into_string(),
    )))
}

/// GET /api/admin/permissions。
#[utoipa::path(
    get,
    path = "/api/admin/permissions",
    operation_id = "listAdminPermissions",
    tag = "管理端角色",
    summary = "列出权限目录",
    description = "返回全部业务权限的 code、稳定名称与分组键（categoryCode），用于角色编辑时的勾选项；分组标题与权限说明由前端按 code 本地化，响应不含展示文案。",
    responses(ApiArray<PermissionView>)
)]
async fn permissions(State(_state): State<Arc<AppState>>) -> Json<ApiResult<Vec<PermissionView>>> {
    let items = Permission::ALL
        .iter()
        .map(|permission| PermissionView {
            code: permission.code(),
            name: permission.name(),
            category_code: permission.category_code(),
        })
        .collect();
    Json(ApiResult::ok(items, current_request_id().into_string()))
}

/// 权限目录条目。
///
/// 结构体名称是内部实现细节，对外组件名由 `#[schema(as = AdminPermissionView)]` 固定，
/// 避免重命名内部类型时悄悄改掉 OpenAPI 组件名。
#[derive(utoipa::ToSchema, Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[schema(as = AdminPermissionView)]
pub(crate) struct PermissionView {
    /// 权限 int code。
    code: i32,
    /// 稳定名称。
    name: &'static str,
    /// 所属分组的稳定键（repository / cargo / rustup / operations / integration / identity）。
    category_code: &'static str,
}

/// 构造角色业务服务。
fn service(state: &AppState) -> Result<AdminRoleService, ApiError> {
    let database = state.require_database().map_err(ApiError::from)?;
    Ok(AdminRoleService::new(database.clone()))
}
