//! 稳定错误码目录。
//!
//! 对外协议只有 43 个 5 位稳定数值码（前 3 位 = 默认 HTTP 状态，后 2 位 = 同状态内语义序号），
//! 与 `docs/protocols/errors.md` 的表一一对应。每个数值码对应且仅对应一个 `ErrorCode` 变体；
//! 历史英文大写错误码已按语义合并并删除，新增代码直接使用下表的规范变体。
//!
//! 43 个规范变体（变体名 → 数值码，语义取默认消息）：
//! - `CargoOwnerLast` → `40001`：不能删除 crate 的最后一个 owner
//! - `DefaultProxyBindingDeleteDenied` → `40002`：默认代理绑定由系统自动维护，不允许删除，请改为禁用
//! - `CargoExportFileNameInvalid` → `40003`：Cargo 导出产物文件名不合法
//! - `CargoRepositoryZipMissingEntry` → `40004`：ZIP 缺少 manifest 声明的条目
//! - `ProxyRepositoryUrlTemplateUnsupported` → `40005`：Cargo 端点必须填写下载根地址，不能保存 {crate} 或 {version} 模板
//! - `CargoExportRegistryLimitExceeded` → `40006`：Cargo 导出 registry 数量超限
//! - `RustupRepositoryV2FeatureUnsupported` → `40007`：rustup v2 包特性不受支持
//! - `ValidationFailed` → `40008`：请求参数校验失败
//! - `OperationNotAllowed` → `40009`：当前操作不被允许
//! - `AdminUnauthorized` → `40101`：管理端凭据缺失或无效
//! - `CargoOwnerForbidden` → `40301`：当前用户无权修改 Cargo owner
//! - `CargoAuthInvalid` → `40302`：Cargo token 无效或用户已禁用
//! - `AdminForbidden` → `40303`：当前账号权限不足
//! - `CargoIndexPathMismatch` → `40401`：Cargo index 路径与 crate 名称不匹配
//! - `ArtifactFileNotFound` → `40402`：制品文件不存在
//! - `RouteNotFound` → `40403`：请求的接口不存在
//! - `ResourceNotFound` → `40404`：资源不存在
//! - `HttpMethodNotAllowed` → `40501`：请求方法不支持
//! - `RequestTimeout` → `40801`：请求处理超时
//! - `ArtifactDuplicate` → `40901`：制品已存在
//! - `ExportCapacityBusy` → `40902`：当前已有重型导出任务执行，请稍后重试
//! - `ExportCapacityInsufficient` → `40903`：导出目录容量或磁盘空间不足
//! - `ImportCapacityInsufficient` → `40904`：导入目标磁盘可用空间不足
//! - `CargoRepositoryExportFileCorrupted` → `40905`：Cargo 导出源文件已损坏
//! - `CargoRepositoryExportFileMissing` → `40906`：Cargo 导出源文件缺失
//! - `RustupSyncTaskRequired` → `40907`：rustup 二进制下载必须通过 /api/rustup/sync-tasks 创建后台任务
//! - `ResourceDuplicate` → `40908`：资源已存在
//! - `ResourceInUse` → `40909`：资源仍被其他配置引用
//! - `HttpRangeNotSatisfiable` → `41601`：请求的文件 Range 无法满足
//! - `CrateLicenseDenied` → `42201`：crate 许可证不被允许
//! - `LocalScanCrateMetadataInvalid` → `42202`：本地扫描发现的 crate 元数据无效
//! - `CargoPublishConcurrencyLimit` → `42901`：Cargo 发布并发数已达上限，请稍后重试
//! - `AdminLoginRateLimited` → `42902`：登录失败次数过多，请稍后再试
//! - `InternalError` → `50001`：未预期服务端错误
//! - `CargoExportJsonInvalid` → `50002`：Cargo 导出任务 JSON 序列化失败
//! - `RustupBundledReleaseCatalogMissing` → `50003`：内置 rustup 发布目录缺失
//! - `LocalScanArchiveTargetExhausted` → `50004`：归档目标名称已耗尽
//! - `CargoExportDownloadFailed` → `50005`：Cargo 导出文件下载失败
//! - `ProxyUpstreamInvalid` → `50201`：代理上游配置或响应无效
//! - `ProxyTextTooLarge` → `50202`：代理上游文本响应超过大小限制
//! - `ProxyUpstreamError` → `50203`：代理上游请求失败
//! - `JobQueueUnavailable` → `50301`：任务队列不可用，请稍后重试
//! - `ServiceNotReady` → `50302`：服务未就绪
//!
//! 发布后数值码与默认 HTTP 状态不可复用；新增错误码应先改 `docs/protocols/errors.md`，
//! 在本文件的 `canonical` 表中追加变体，并补充本文件测试与文档同步。

use std::fmt;

/// 由规范变体表生成错误码枚举与查询方法。
///
/// `canonical` 记录顺序即 `ErrorCode::ALL` 与文档码表顺序。
macro_rules! error_codes {
    (
        canonical {
            $($code:literal => $canonical:ident ($status:literal, $message:literal),)*
        }
    ) => {
        /// 业务错误码（对外为纯数值）。
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub enum ErrorCode {
            $(
                #[doc = $message]
                $canonical,
            )*
        }

        impl ErrorCode {
            /// 全部错误码变体（按数值码升序），顺序与 `docs/protocols/errors.md` 的码表一致。
            pub const ALL: &[Self] = &[$(Self::$canonical,)*];

            /// 对外数值错误码（HTTP 状态前 3 位 + 语义序号）。
            pub const fn as_code(self) -> u16 {
                match self {
                    $(Self::$canonical => $code,)*
                }
            }

            /// 默认 HTTP 状态码。
            pub const fn status(self) -> u16 {
                match self {
                    $(Self::$canonical => $status,)*
                }
            }

            /// 默认中文提示语。
            pub const fn default_message(self) -> &'static str {
                match self {
                    $(Self::$canonical => $message,)*
                }
            }

            /// 由对外数值码取得对应变体；未知数值码返回 None。
            pub const fn from_code(code: u16) -> Option<Self> {
                match code {
                    $($code => Some(Self::$canonical),)*
                    _ => None,
                }
            }
        }

        impl fmt::Display for ErrorCode {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", self.as_code())
            }
        }
    }
}

error_codes! {
    canonical {
        40001 => CargoOwnerLast (400, "不能删除 crate 的最后一个 owner"),
        40002 => DefaultProxyBindingDeleteDenied (400, "默认代理绑定由系统自动维护，不允许删除，请改为禁用"),
        40003 => CargoExportFileNameInvalid (400, "Cargo 导出产物文件名不合法"),
        40004 => CargoRepositoryZipMissingEntry (400, "ZIP 缺少 manifest 声明的条目"),
        40005 => ProxyRepositoryUrlTemplateUnsupported (400, "Cargo 端点必须填写下载根地址，不能保存 {crate} 或 {version} 模板"),
        40006 => CargoExportRegistryLimitExceeded (400, "Cargo 导出 registry 数量超限"),
        40007 => RustupRepositoryV2FeatureUnsupported (400, "rustup v2 包特性不受支持"),
        40008 => ValidationFailed (400, "请求参数校验失败"),
        40009 => OperationNotAllowed (400, "当前操作不被允许"),
        40101 => AdminUnauthorized (401, "管理端凭据缺失或无效"),
        40301 => CargoOwnerForbidden (403, "当前用户无权修改 Cargo owner"),
        40302 => CargoAuthInvalid (403, "Cargo token 无效或用户已禁用"),
        40303 => AdminForbidden (403, "当前账号权限不足"),
        40401 => CargoIndexPathMismatch (404, "Cargo index 路径与 crate 名称不匹配"),
        40402 => ArtifactFileNotFound (404, "制品文件不存在"),
        40403 => RouteNotFound (404, "请求的接口不存在"),
        40404 => ResourceNotFound (404, "资源不存在"),
        40501 => HttpMethodNotAllowed (405, "请求方法不支持"),
        40801 => RequestTimeout (408, "请求处理超时"),
        40901 => ArtifactDuplicate (409, "制品已存在"),
        40902 => ExportCapacityBusy (409, "当前已有重型导出任务执行，请稍后重试"),
        40903 => ExportCapacityInsufficient (409, "导出目录容量或磁盘空间不足"),
        40904 => ImportCapacityInsufficient (409, "导入目标磁盘可用空间不足"),
        40905 => CargoRepositoryExportFileCorrupted (409, "Cargo 导出源文件已损坏"),
        40906 => CargoRepositoryExportFileMissing (409, "Cargo 导出源文件缺失"),
        40907 => RustupSyncTaskRequired (409, "rustup 二进制下载必须通过 /api/rustup/sync-tasks 创建后台任务"),
        40908 => ResourceDuplicate (409, "资源已存在"),
        40909 => ResourceInUse (409, "资源仍被其他配置引用"),
        41601 => HttpRangeNotSatisfiable (416, "请求的文件 Range 无法满足"),
        42201 => CrateLicenseDenied (422, "crate 许可证不被允许"),
        42202 => LocalScanCrateMetadataInvalid (422, "本地扫描发现的 crate 元数据无效"),
        42901 => CargoPublishConcurrencyLimit (429, "Cargo 发布并发数已达上限，请稍后重试"),
        42902 => AdminLoginRateLimited (429, "登录失败次数过多，请稍后再试"),
        50001 => InternalError (500, "未预期服务端错误"),
        50002 => CargoExportJsonInvalid (500, "Cargo 导出任务 JSON 序列化失败"),
        50003 => RustupBundledReleaseCatalogMissing (500, "内置 rustup 发布目录缺失"),
        50004 => LocalScanArchiveTargetExhausted (500, "归档目标名称已耗尽"),
        50005 => CargoExportDownloadFailed (500, "Cargo 导出文件下载失败"),
        50201 => ProxyUpstreamInvalid (502, "代理上游配置或响应无效"),
        50202 => ProxyTextTooLarge (502, "代理上游文本响应超过大小限制"),
        50203 => ProxyUpstreamError (502, "代理上游请求失败"),
        50301 => JobQueueUnavailable (503, "任务队列不可用，请稍后重试"),
        50302 => ServiceNotReady (503, "服务未就绪"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 文档中的数值错误码目录原文，测试据此逐行核对，防止代码与文档漂移。
    const CATALOG_DOC: &str = include_str!("../../../../docs/protocols/errors.md");

    /// 文档 HTTP 列使用的 canonical reason 短语到状态码的映射。
    fn documented_status(phrase: &str) -> Option<u16> {
        let status = match phrase {
            "BAD GATEWAY" => 502,
            "BAD REQUEST" => 400,
            "CONFLICT" => 409,
            "FORBIDDEN" => 403,
            "INTERNAL SERVER ERROR" => 500,
            "METHOD NOT ALLOWED" => 405,
            "NOT FOUND" => 404,
            "REQUEST TIMEOUT" => 408,
            "REQUESTED RANGE NOT SATISFIABLE" => 416,
            "SERVICE UNAVAILABLE" => 503,
            "TOO MANY REQUESTS" => 429,
            "UNAUTHORIZED" => 401,
            "UNPROCESSABLE ENTITY" => 422,
            _ => return None,
        };
        Some(status)
    }

    /// 解析文档表格的一行，返回 (数值码, HTTP 短语, 默认消息)。
    /// 表格前 3 列为：数值码 | HTTP | 默认消息（split 后首尾为空串）。
    fn parse_row(line: &str) -> Option<(u16, &str, &str)> {
        let cells: Vec<&str> = line.split('|').map(str::trim).collect();
        if cells.len() < 5 {
            return None;
        }
        let number: u16 = cells[1].parse().ok()?;
        Some((number, cells[2], cells[3]))
    }

    /// 数值码前三位等于默认 HTTP 状态。
    fn numeric_status(code: u16) -> u16 {
        code / 100
    }

    #[test]
    fn catalog_has_43_codes() {
        assert_eq!(ErrorCode::ALL.len(), 43);
    }

    #[test]
    fn codes_are_unique_and_status_consistent() {
        let mut codes = Vec::new();
        for code in ErrorCode::ALL {
            codes.push(code.as_code());
            assert_eq!(
                numeric_status(code.as_code()),
                code.status(),
                "{code:?} 的数值码前三位与 HTTP 状态不一致"
            );
        }
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), 43);
    }

    #[test]
    fn statuses_are_valid_http_codes() {
        for code in ErrorCode::ALL {
            let status = code.status();
            assert!((400..=599).contains(&status), "{:?} -> {}", code, status);
        }
    }

    #[test]
    fn catalog_matches_documentation() {
        let documented: Vec<(u16, &str, &str)> =
            CATALOG_DOC.lines().filter_map(parse_row).collect();
        assert_eq!(
            documented.len(),
            ErrorCode::ALL.len(),
            "docs/protocols/errors.md 的数值码行数与 ErrorCode 变体数量不一致"
        );
        for (offset, (number, phrase, message)) in documented.into_iter().enumerate() {
            let variant = ErrorCode::ALL[offset];
            assert_eq!(
                variant.as_code(),
                number,
                "文档第 {} 行数值码与 ErrorCode::ALL 顺序不一致",
                offset + 1
            );
            assert_eq!(
                Some(numeric_status(number)),
                documented_status(phrase),
                "数值码 {number} 的 HTTP 状态与文档不一致"
            );
            assert_eq!(
                variant.default_message(),
                message,
                "数值码 {number} 的默认消息与文档不一致"
            );
        }
    }

    #[test]
    fn from_code_round_trips_and_rejects_unknown() {
        for variant in ErrorCode::ALL {
            assert_eq!(ErrorCode::from_code(variant.as_code()), Some(*variant));
        }
        assert_eq!(ErrorCode::from_code(0), None);
        assert_eq!(ErrorCode::from_code(65535), None);
    }
}
