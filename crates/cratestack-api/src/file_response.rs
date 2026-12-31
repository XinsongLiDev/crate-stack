//! HTTP 文件响应构造：强 ETag、Last-Modified、`Range` 与 304。
//!
//! 全部下载类端点（制品、Cargo crate、仓库包、rustup 缓存）都经由
//! [`file_response_with_cache`] 生成响应：它先由 [`FileResponse::from_path`] 读取元数据，
//! 再交给 [`build_file_response`] 处理条件请求与分段。下载接口直接返回二进制流，
//! 不套统一响应包装；条件请求与分段下载的语义按 RFC 9110 实现。

use std::num::NonZeroUsize;
use std::time::SystemTime;

use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use chrono::{DateTime, Timelike, Utc};
use cratestack_common::{AppError, ErrorCode};
use headers::{
    ContentRange, ETag, HeaderMapExt, IfModifiedSince, IfNoneMatch, IfRange, LastModified,
};
use http_range_header::parse_range_header_with_max_ranges;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;

use crate::http_util::header_str;

/// `Accept-Ranges` 值。
pub const ACCEPT_RANGES_BYTES: &str = "bytes";

/// 文件响应参数。
#[derive(Debug, Clone)]
pub struct FileResponse {
    /// 文件绝对路径。
    pub path: std::path::PathBuf,
    /// 下载文件名。
    pub file_name: String,
    /// 媒体类型。
    pub content_type: String,
    /// 是否内联展示（否则为附件下载）。
    pub inline: bool,
    /// 强 ETag，已含引号；为空表示不发送。
    pub etag: Option<String>,
    /// 文件字节数。
    pub size: u64,
    /// 文件最后修改时间；元数据不提供时省略 Last-Modified，不伪造当前时间。
    pub last_modified: Option<DateTime<Utc>>,
}

impl FileResponse {
    /// 由路径、文件名与媒体类型构造，自动读取元数据。
    pub async fn from_path(
        path: impl Into<std::path::PathBuf>,
        file_name: impl Into<String>,
        content_type: impl Into<String>,
        inline: bool,
        etag: Option<String>,
    ) -> Result<Self, AppError> {
        let path = path.into();
        let metadata = tokio::fs::metadata(&path).await.map_err(|error| {
            tracing::warn!(path = %path.display(), error = %error, "读取文件元数据失败");
            AppError::new(ErrorCode::ArtifactFileNotFound)
        })?;
        if !metadata.is_file() {
            return Err(AppError::new(ErrorCode::ArtifactFileNotFound));
        }
        let last_modified = match metadata.modified() {
            Ok(modified) => Some(DateTime::<Utc>::from(modified)),
            Err(error) => {
                tracing::warn!(path = %path.display(), error = %error, "读取文件修改时间失败，省略 Last-Modified");
                None
            }
        };
        Ok(Self {
            path,
            file_name: file_name.into(),
            content_type: content_type.into(),
            inline,
            etag,
            size: metadata.len(),
            last_modified,
        })
    }
}

/// 构造文件响应，处理 `If-None-Match`、`If-Modified-Since`、`If-Range` 与 `Range`。
pub async fn build_file_response(
    response: FileResponse,
    headers: &HeaderMap,
) -> Result<Response, AppError> {
    if is_not_modified(headers, response.etag.as_deref(), response.last_modified) {
        let mut result = Response::new(Body::empty());
        *result.status_mut() = StatusCode::NOT_MODIFIED;
        apply_validators(&mut result, &response);
        return Ok(result);
    }

    let range = range_header(headers).filter(|_value| if_range_matches(headers, &response));
    match range {
        None => full_response(response).await,
        Some(value) => match resolve_range(value, response.size) {
            RangeResolution::Satisfiable(range) => partial_response(response, range).await,
            RangeResolution::Unsatisfiable => Ok(range_not_satisfiable(&response)),
            RangeResolution::Ignore => full_response(response).await,
        },
    }
}

/// 由文件路径直接构造下载响应，可按需附加 `Cache-Control`。
///
/// 这是全部下载端点的唯一入口：读取元数据、处理条件请求与分段、附加缓存策略都在这里，
/// 端点自己只负责给出路径、文件名、媒体类型与 ETag，避免各处各写一遍
/// 「先 `from_path` 再 `build_file_response` 再插 `Cache-Control`」。
pub async fn file_response_with_cache(
    path: impl Into<std::path::PathBuf>,
    file_name: impl Into<String>,
    content_type: impl Into<String>,
    etag: Option<String>,
    cache_control: Option<&'static str>,
    headers: &HeaderMap,
) -> Result<Response, AppError> {
    let file = FileResponse::from_path(path, file_name, content_type, false, etag).await?;
    let mut response = build_file_response(file, headers).await?;
    if let Some(value) = cache_control {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static(value));
    }
    Ok(response)
}

/// 完整文件响应。
async fn full_response(response: FileResponse) -> Result<Response, AppError> {
    let body = stream_body(&response.path, 0, response.size).await?;
    let mut result = Response::new(body);
    result.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&response.content_type).map_err(invalid_header)?,
    );
    result.headers_mut().insert(
        header::CONTENT_LENGTH,
        HeaderValue::from_str(&response.size.to_string()).map_err(invalid_header)?,
    );
    result.headers_mut().insert(
        header::ACCEPT_RANGES,
        HeaderValue::from_static(ACCEPT_RANGES_BYTES),
    );
    result.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&content_disposition(&response.file_name, response.inline))
            .map_err(invalid_header)?,
    );
    apply_validators(&mut result, &response);
    Ok(result)
}

/// 206 分段响应。
async fn partial_response(response: FileResponse, range: ByteRange) -> Result<Response, AppError> {
    let length = range.length();
    let body = stream_body(&response.path, range.start, length).await?;
    let mut result = Response::new(body);
    *result.status_mut() = StatusCode::PARTIAL_CONTENT;
    result.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&response.content_type).map_err(invalid_header)?,
    );
    result.headers_mut().insert(
        header::CONTENT_LENGTH,
        HeaderValue::from_str(&length.to_string()).map_err(invalid_header)?,
    );
    let content_range = ContentRange::bytes(range.start..=range.end, response.size)
        .map_err(|_| AppError::from(ErrorCode::InternalError))?;
    result.headers_mut().typed_insert(content_range);
    result.headers_mut().insert(
        header::ACCEPT_RANGES,
        HeaderValue::from_static(ACCEPT_RANGES_BYTES),
    );
    result.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&content_disposition(&response.file_name, response.inline))
            .map_err(invalid_header)?,
    );
    apply_validators(&mut result, &response);
    Ok(result)
}

/// 416 响应。
fn range_not_satisfiable(response: &FileResponse) -> Response {
    let mut result = Response::new(Body::empty());
    *result.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
    result
        .headers_mut()
        .insert(header::CONTENT_LENGTH, HeaderValue::from_static("0"));
    result.headers_mut().insert(
        header::ACCEPT_RANGES,
        HeaderValue::from_static(ACCEPT_RANGES_BYTES),
    );
    result
        .headers_mut()
        .typed_insert(ContentRange::unsatisfied_bytes(response.size));
    apply_validators(&mut result, response);
    result
}

/// 写入 `ETag` 与 `Last-Modified`。
fn apply_validators(response: &mut Response, file: &FileResponse) {
    if let Some(etag) = file
        .etag
        .as_deref()
        .and_then(|value| value.parse::<ETag>().ok())
    {
        response.headers_mut().typed_insert(etag);
    }
    if let Some(last_modified) = file.last_modified {
        response
            .headers_mut()
            .typed_insert(LastModified::from(SystemTime::from(last_modified)));
    }
}

/// 下载流每次从文件读取的字节数。
///
/// 与网络分片大小同量级：64 KiB 时单个大文件要走数千次 read 系统调用，
/// 1 MiB 把调用次数降到百分之一量级，同时仍是可接受的单块内存占用。
const STREAM_BUFFER_SIZE: usize = 1024 * 1024;

/// 以流式 Body 打开文件，避免整文件读入内存造成高水位峰值。
///
/// 精确限定产出 length 字节，与 Content-Length 一致；ReaderStream 按
/// STREAM_BUFFER_SIZE 持续产出，读取错误通过 Body 的 stream 传播。
async fn stream_body(path: &std::path::Path, offset: u64, length: u64) -> Result<Body, AppError> {
    let mut file = tokio::fs::File::open(path).await.map_err(|error| {
        tracing::warn!(path = %path.display(), error = %error, "打开文件失败");
        AppError::new(ErrorCode::ArtifactFileNotFound)
    })?;
    if offset > 0 {
        file.seek(std::io::SeekFrom::Start(offset))
            .await
            .map_err(io_error)?;
    }
    let reader = file.take(length);
    Ok(Body::from_stream(ReaderStream::with_capacity(
        reader,
        STREAM_BUFFER_SIZE,
    )))
}

/// 字节区间。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    /// 起始偏移。
    pub start: u64,
    /// 结束偏移（含）。
    pub end: u64,
}

impl ByteRange {
    /// 区间长度。
    pub fn length(&self) -> u64 {
        self.end - self.start + 1
    }
}

/// `Range` 头的处理结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeResolution {
    /// 单段且可满足，返回 `206`。
    Satisfiable(ByteRange),
    /// 语法合法但无法满足，返回 `416` 与 `Content-Range: bytes */<size>`。
    Unsatisfiable,
    /// 非法、未知单位或多段，按 RFC 9110 忽略 `Range` 返回完整内容。
    Ignore,
}

/// 解析单段 `Range` 头并区分可满足、不可满足与应忽略三种结果。
///
/// 语法错误、未知单位与多段范围一律忽略（RFC 9110 允许服务端忽略 `Range`），
/// 只有语法合法但全部区间落在文件范围外时返回 `Unsatisfiable`。
pub fn resolve_range(header_value: &str, size: u64) -> RangeResolution {
    let Some(max_ranges) = NonZeroUsize::new(1) else {
        return RangeResolution::Ignore;
    };
    let Ok(parsed) = parse_range_header_with_max_ranges(header_value.trim(), max_ranges) else {
        return RangeResolution::Ignore;
    };
    match parsed.validate(size) {
        Ok(ranges) if ranges.len() == 1 => {
            let range = &ranges[0];
            RangeResolution::Satisfiable(ByteRange {
                start: *range.start(),
                end: *range.end(),
            })
        }
        Ok(_) => RangeResolution::Ignore,
        Err(http_range_header::RangeUnsatisfiableError::Unsatisfiable) => {
            RangeResolution::Unsatisfiable
        }
        Err(_) => RangeResolution::Ignore,
    }
}

/// 条件请求是否命中。
pub(crate) fn is_not_modified(
    headers: &HeaderMap,
    etag: Option<&str>,
    last_modified: Option<DateTime<Utc>>,
) -> bool {
    if headers.contains_key(header::IF_NONE_MATCH) {
        let Some(if_none_match) = headers.typed_get::<IfNoneMatch>() else {
            return false;
        };
        let Some(current) = etag.and_then(|value| value.parse::<ETag>().ok()) else {
            return header_str(headers, header::IF_NONE_MATCH.as_str())
                .is_some_and(|value| value.trim() == "*");
        };
        return !if_none_match.precondition_passes(&current);
    }
    let Some(if_modified_since) = headers.typed_get::<IfModifiedSince>() else {
        return false;
    };
    let Some(last_modified) = last_modified else {
        return false;
    };
    let since = DateTime::<Utc>::from(SystemTime::from(if_modified_since));
    truncate_to_seconds(last_modified) <= truncate_to_seconds(since)
}

/// `If-Range` 校验：不匹配时忽略 `Range`，返回完整内容。
fn if_range_matches(headers: &HeaderMap, file: &FileResponse) -> bool {
    if !headers.contains_key(header::IF_RANGE) {
        return true;
    }
    let Some(if_range) = headers.typed_get::<IfRange>() else {
        return false;
    };
    let current_etag = file
        .etag
        .as_deref()
        .and_then(|value| value.parse::<ETag>().ok());
    let last_modified = file
        .last_modified
        .map(|value| LastModified::from(SystemTime::from(value)));
    !if_range.is_modified(current_etag.as_ref(), last_modified.as_ref())
}

/// 读取 `Range` 头。
fn range_header(headers: &HeaderMap) -> Option<&str> {
    header_str(headers, header::RANGE.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// 构造 `Content-Disposition`。
///
/// 文件名来自请求与用户输入，直接拼接会允许响应头注入（CR/LF）与引号逃逸，
/// 因此这里的规则是：
///
/// - 去掉控制字符与引号，保留可打印 ASCII 与全部非 ASCII 字符；
/// - 非法字符替换为 `_`，空结果回退为 `download`；
/// - 仅含可打印 ASCII 时输出 `filename="..."`，
///   否则额外输出 RFC 6266 的 `filename*=UTF-8''...`（百分号编码）作为兼容分支。
fn content_disposition(file_name: &str, inline: bool) -> String {
    let kind = if inline { "inline" } else { "attachment" };
    let safe = sanitize_file_name(file_name);
    if safe.is_ascii() {
        return format!("{kind}; filename=\"{safe}\"");
    }
    // HeaderValue 只接受可见 ASCII：非 ASCII 文件名放进 RFC 5987 的 filename*，
    // 同时给出 ASCII 兜底名，老客户端也能拿到可用的文件名。
    let fallback: String = safe
        .chars()
        .map(|ch| if ch.is_ascii() { ch } else { '_' })
        .collect();
    let fallback = sanitize_file_name(&fallback);
    format!(
        "{kind}; filename=\"{fallback}\"; filename*=UTF-8''{}",
        percent_encode(&safe)
    )
}

/// 清洗下载文件名，剔除控制字符、引号与路径分隔符。
fn sanitize_file_name(file_name: &str) -> String {
    let cleaned: String = file_name
        .chars()
        .map(|ch| match ch {
            '"' | '\\' | '/' | ':' | '*' | '?' | '<' | '>' | '|' => '_',
            ch if ch.is_control() => '_',
            ch => ch,
        })
        .collect();
    let trimmed = cleaned.trim_matches(|ch: char| ch == '.' || ch.is_whitespace());
    if trimmed.is_empty() {
        "download".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// RFC 3986 unreserved 字符集之外全部百分号编码。
const RFC3986_UNRESERVED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// 使用 percent-encoding 按 RFC 3986 编码文件名。
fn percent_encode(value: &str) -> String {
    utf8_percent_encode(value, RFC3986_UNRESERVED).to_string()
}

fn truncate_to_seconds(value: DateTime<Utc>) -> DateTime<Utc> {
    value.with_nanosecond(0).unwrap_or(value)
}

fn invalid_header(error: axum::http::header::InvalidHeaderValue) -> AppError {
    AppError::from(ErrorCode::InternalError).with_source(error)
}

fn io_error(error: std::io::Error) -> AppError {
    tracing::warn!(error = %error, "读取文件失败");
    AppError::new(ErrorCode::ArtifactFileNotFound)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_closed_range() {
        let range = resolve_range("bytes=0-9", 100);
        let RangeResolution::Satisfiable(range) = range else {
            panic!("应解析成功: {range:?}");
        };
        assert_eq!(range, ByteRange { start: 0, end: 9 });
        assert_eq!(range.length(), 10);
    }

    #[test]
    fn parses_suffix_range() {
        let range = resolve_range("bytes=-10", 100);
        let RangeResolution::Satisfiable(range) = range else {
            panic!("应解析成功: {range:?}");
        };
        assert_eq!(range, ByteRange { start: 90, end: 99 });
    }

    #[test]
    fn clamps_end_beyond_size() {
        let RangeResolution::Satisfiable(range) = resolve_range("bytes=90-200", 100) else {
            panic!("应解析成功");
        };
        assert_eq!(range.end, 99);
    }

    #[test]
    fn clamps_suffix_larger_than_file() {
        let RangeResolution::Satisfiable(range) = resolve_range("bytes=-200", 100) else {
            panic!("应解析成功");
        };
        assert_eq!(range, ByteRange { start: 0, end: 99 });
        assert_eq!(
            resolve_range("bytes=-0", 100),
            RangeResolution::Unsatisfiable
        );
    }

    #[test]
    fn ignores_malformed_and_multi_range_but_rejects_unsatisfiable() {
        assert_eq!(resolve_range("bytes=0-1,3-4", 100), RangeResolution::Ignore);
        assert_eq!(
            resolve_range("bytes=100-200", 100),
            RangeResolution::Unsatisfiable
        );
        assert_eq!(resolve_range("bytes=5-1", 100), RangeResolution::Ignore);
        assert_eq!(resolve_range("items=0-1", 100), RangeResolution::Ignore);
        assert_eq!(resolve_range("bytes=abc", 100), RangeResolution::Ignore);
        assert_eq!(
            resolve_range("bytes=0-0", 0),
            RangeResolution::Unsatisfiable
        );
    }

    #[test]
    fn conditional_headers_follow_typed_rfc_semantics() {
        let at = |seconds| DateTime::<Utc>::from_timestamp(seconds, 0).expect("时间有效");
        let mut headers = HeaderMap::new();
        headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("W/\"abc\""));
        headers.typed_insert(IfModifiedSince::from(SystemTime::from(at(2_000))));
        assert!(is_not_modified(&headers, Some("\"abc\""), Some(at(1_000))));
        headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("\"other\""));
        assert!(!is_not_modified(&headers, Some("\"abc\""), Some(at(1_000))));
        headers.remove(header::IF_NONE_MATCH);
        assert!(is_not_modified(&headers, Some("\"abc\""), Some(at(2_000))));
        assert!(is_not_modified(&headers, Some("\"abc\""), Some(at(1_000))));
        assert!(!is_not_modified(&headers, Some("\"abc\""), Some(at(3_000))));
        assert!(!is_not_modified(&headers, Some("\"abc\""), None));
        headers.insert(
            header::IF_MODIFIED_SINCE,
            HeaderValue::from_static("not-a-date"),
        );
        assert!(!is_not_modified(&headers, Some("\"abc\""), Some(at(1_000))));
    }

    #[test]
    fn if_range_requires_strong_etag_or_fresh_date() {
        let at = |seconds| DateTime::<Utc>::from_timestamp(seconds, 0).expect("时间有效");
        let file = FileResponse {
            path: std::path::PathBuf::new(),
            file_name: "demo.crate".to_owned(),
            content_type: "application/gzip".to_owned(),
            inline: false,
            etag: Some("\"abc\"".to_owned()),
            size: 10,
            last_modified: Some(at(2_000)),
        };
        let mut headers = HeaderMap::new();
        headers.insert(header::IF_RANGE, HeaderValue::from_static("\"abc\""));
        assert!(if_range_matches(&headers, &file));
        headers.insert(header::IF_RANGE, HeaderValue::from_static("W/\"abc\""));
        assert!(!if_range_matches(&headers, &file));
        headers.insert(header::IF_RANGE, HeaderValue::from_static("\"other\""));
        assert!(!if_range_matches(&headers, &file));
        headers.typed_insert(IfRange::date(SystemTime::from(at(1_000))));
        assert!(!if_range_matches(&headers, &file));
        headers.typed_insert(IfRange::date(SystemTime::from(at(2_000))));
        assert!(if_range_matches(&headers, &file));
    }

    #[test]
    fn content_disposition_strips_quotes() {
        assert_eq!(
            content_disposition("a\"b.crate", false),
            "attachment; filename=\"a_b.crate\""
        );
    }

    #[test]
    fn content_disposition_rejects_header_injection() {
        let value = content_disposition("evil\r\nSet-Cookie: x=1\r\n\r\n.crate", false);
        assert!(
            !value.contains('\r') && !value.contains('\n'),
            "不得残留换行：{value}"
        );
        assert!(value.starts_with("attachment; filename=\""));
    }

    #[test]
    fn content_disposition_falls_back_for_empty_name() {
        assert_eq!(
            content_disposition("", true),
            "inline; filename=\"download\""
        );
        assert_eq!(
            content_disposition("..", false),
            "attachment; filename=\"download\""
        );
        assert_eq!(
            content_disposition("..\\..\\etc\\passwd", false),
            "attachment; filename=\"_.._etc_passwd\""
        );
    }

    #[test]
    fn content_disposition_encodes_non_ascii() {
        let value = content_disposition("依赖包-1.0.crate", false);
        assert_eq!(
            value,
            "attachment; filename=\"___-1.0.crate\"; filename*=UTF-8''%E4%BE%9D%E8%B5%96%E5%8C%85-1.0.crate"
        );
    }

    #[tokio::test]
    async fn file_response_with_cache_serves_file_and_cache_control() {
        let dir = std::env::temp_dir().join(format!("cratestack-file-{}", uuid_like()));
        std::fs::create_dir_all(&dir).expect("创建临时目录");
        let path = dir.join("demo.crate");
        std::fs::write(&path, b"payload").expect("写入临时文件");

        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("localhost"));
        let response = file_response_with_cache(
            path.clone(),
            "demo.crate",
            "application/gzip",
            Some("\"abc\"".to_owned()),
            Some("public, max-age=31536000, immutable"),
            &headers,
        )
        .await
        .expect("应构造成功");
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok()),
            Some("7")
        );
        assert_eq!(
            response
                .headers()
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("public, max-age=31536000, immutable")
        );
        assert_eq!(
            response
                .headers()
                .get(header::ETAG)
                .and_then(|v| v.to_str().ok()),
            Some("\"abc\"")
        );

        // Windows 上响应体流仍持有文件句柄，先释放响应再删除临时目录。
        drop(response);
        std::fs::remove_dir_all(&dir).expect("清理临时目录");
    }

    #[tokio::test]
    async fn file_response_with_cache_honours_matching_etag() {
        let dir = std::env::temp_dir().join(format!("cratestack-file-etag-{}", uuid_like()));
        std::fs::create_dir_all(&dir).expect("创建临时目录");
        let path = dir.join("demo.crate");
        std::fs::write(&path, b"payload").expect("写入临时文件");

        let mut headers = HeaderMap::new();
        headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("\"abc\""));
        let response = file_response_with_cache(
            path,
            "demo.crate",
            "application/gzip",
            Some("\"abc\"".to_owned()),
            None,
            &headers,
        )
        .await
        .expect("应构造成功");
        assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
        assert!(
            response.headers().get(header::CACHE_CONTROL).is_none(),
            "未指定缓存策略时不得写入 Cache-Control"
        );

        drop(response);
        std::fs::remove_dir_all(&dir).expect("清理临时目录");
    }

    #[tokio::test]
    async fn file_response_with_cache_reports_missing_file() {
        let headers = HeaderMap::new();
        let error = file_response_with_cache(
            std::env::temp_dir().join("cratestack-missing-file-does-not-exist.crate"),
            "missing.crate",
            "application/gzip",
            None,
            None,
            &headers,
        )
        .await
        .expect_err("文件不存在必须报错");
        assert_eq!(
            error.code(),
            cratestack_common::ErrorCode::ArtifactFileNotFound
        );
    }

    /// 生成不依赖 `uuid` 依赖的唯一后缀。
    fn uuid_like() -> String {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos().to_string())
            .unwrap_or_else(|_| "0".to_owned())
    }

    #[test]
    fn truncates_to_seconds() {
        let value = cratestack_common::time::now()
            .with_nanosecond(123_456_789)
            .expect("纳秒合法");
        assert_eq!(truncate_to_seconds(value).nanosecond(), 0);
    }
}
