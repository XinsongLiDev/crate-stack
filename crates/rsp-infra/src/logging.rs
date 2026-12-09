//! 文件日志：按自然日切分、单文件大小滚动、超期 gzip 归档与总量清理。
//!
//! 文件名约定：rsp-YYYY-MM-DD.log，同一天内超出大小上限时滚动为
//! rsp-YYYY-MM-DD.N.log（N 从 1 递增）；压缩后追加 .gz。
//! 没有日志数据的日期不会产生任何文件，自然也不会产生归档。

use std::fs::{self, File, FileTimes, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use std::str::FromStr as _;

use chrono::{DateTime, FixedOffset, Local, NaiveDate, Utc};
use chrono_tz::Tz as IanaTimeZone;
use flate2::Compression;
use flate2::write::GzEncoder;
use rsp_config::{LogFormat, LogTimezone, LoggingConfig};
use tracing_subscriber::Layer as _;
use tracing_subscriber::Registry;
use tracing_subscriber::field::MakeVisitor;
use tracing_subscriber::fmt::format::{DefaultFields, DefaultVisitor, Writer};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// 按配置时区格式化日志时间戳。
#[derive(Clone)]
struct ConfiguredTimer {
    zone: LogTimezone,
}

impl ConfiguredTimer {
    fn now(&self) -> DateTime<FixedOffset> {
        configured_now(&self.zone)
    }
}

/// 取配置时区下的当前时刻（带实际 UTC 偏移）。
fn configured_now(zone: &LogTimezone) -> DateTime<FixedOffset> {
    let offset = match zone.as_str().to_ascii_lowercase().as_str() {
        "utc" => Some(0),
        "local" => None,
        value => parse_fixed_offset_public(value),
    };
    if let Some(seconds) = offset {
        let fixed =
            FixedOffset::east_opt(seconds).unwrap_or_else(|| FixedOffset::east_opt(0).unwrap());
        return Local::now().with_timezone(&fixed);
    }
    match IanaTimeZone::from_str(zone.as_str()) {
        Ok(tz) => Local::now().with_timezone(&tz).fixed_offset(),
        Err(_) => Local::now().fixed_offset(),
    }
}

/// 取配置时区下的当天日期，供文件切片与归档判断使用。
fn today_in_zone(zone: &LogTimezone) -> NaiveDate {
    configured_now(zone).date_naive()
}

impl tracing_subscriber::fmt::time::FormatTime for ConfiguredTimer {
    fn format_time(
        &self,
        writer: &mut tracing_subscriber::fmt::format::Writer<'_>,
    ) -> std::fmt::Result {
        // RFC 3339 带时区偏移，跨时区采集时可还原绝对时刻。
        write!(writer, "{}", self.now().to_rfc3339())
    }
}

/// 从公共配置值解析固定偏移；与 rsp-config 的私有解析器保持一致。
fn parse_fixed_offset_public(value: &str) -> Option<i32> {
    let bytes = value.as_bytes();
    if bytes.len() < 5 || !matches!(bytes[0], b'+' | b'-') {
        return None;
    }
    let sign = if bytes[0] == b'-' { -1 } else { 1 };
    let (hour_part, minute_part) = match value.get(1..)?.split_once(':') {
        Some(parts) => {
            if parts.0.len() != 2 || parts.1.len() != 2 {
                return None;
            }
            parts
        }
        None => {
            let rest = value.get(1..)?;
            if rest.len() != 4 {
                return None;
            }
            (&rest[..2], &rest[2..])
        }
    };
    if !hour_part.bytes().all(|b| b.is_ascii_digit())
        || !minute_part.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let hours: i32 = hour_part.parse().ok()?;
    let minutes: i32 = minute_part.parse().ok()?;
    if hours > 23 || minutes > 59 {
        return None;
    }
    Some(sign * (hours * 3600 + minutes * 60))
}

type BoxedLayer = Box<dyn tracing_subscriber::Layer<Registry> + Send + Sync>;

/// 文件通道专用的字段格式器。
///
/// 控制台与文件是两条独立的 layer，但 tracing-subscriber 把 span 字段的格式化结果
/// 缓存在 span extensions 的 `FormattedFields<N>` 里，`N` 就是本层的 FormatFields
/// 类型；两条 layer 用同一个类型时只有先写入的那一层生效，后一层的 `with_ansi(false)`
/// 会被忽略，于是带颜色的 span 字段（如 tower-http 的 request span）就落进了日志文件。
/// 这里包一层独立类型，让文件通道拥有自己的缓存键。
#[derive(Debug, Default)]
struct PlainFileFields(DefaultFields);

impl<'a> MakeVisitor<Writer<'a>> for PlainFileFields {
    type Visitor = DefaultVisitor<'a>;

    fn make_visitor(&self, target: Writer<'a>) -> Self::Visitor {
        self.0.make_visitor(target)
    }
}

/// 初始化全局日志（格式与时区均可配置）。
///
/// 控制台与文件是两条独立的输出通道：`console_enabled` 控制 stdout，`file_enabled`
/// 控制 `directory` 下的滚动文件，两者可任意组合；都为 `false` 时不输出任何日志。
pub fn init_logging(config: &LoggingConfig) -> Result<(), Box<dyn std::error::Error>> {
    let env_filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let timer = ConfiguredTimer {
        zone: config.timezone.clone(),
    };
    let format_marker = match config.format {
        LogFormat::Plain => "plain",
        LogFormat::Json => "json",
    };
    // 过滤器必须逐层挂载：把 EnvFilter 当独立层放进 Vec 时，Vec 的 enabled 取「任一层放行」，
    // 过滤会被旁路（RUST_LOG=off 仍会输出）。
    let mut layers: Vec<BoxedLayer> = Vec::with_capacity(2);
    if config.console_enabled {
        layers.push(match config.format {
            LogFormat::Plain => Box::new(
                tracing_subscriber::fmt::layer()
                    .with_timer(timer.clone())
                    .with_writer(io::stdout)
                    .with_filter(env_filter.clone()),
            ),
            LogFormat::Json => Box::new(
                tracing_subscriber::fmt::layer()
                    .json()
                    .with_timer(timer.clone())
                    .with_writer(io::stdout)
                    .with_filter(env_filter.clone()),
            ),
        });
    }
    if config.file_enabled {
        fs::create_dir_all(&config.directory)?;
        let writer = RotatingFileWriter::new(config)?;
        maintain(
            &config.directory,
            config.archive_after_days,
            config.max_total_size.as_bytes(),
            today_in_zone(&config.timezone),
            None,
        )?;
        // 文件通道必须自己持有 FormatFields 类型（PlainFileFields），否则 span 字段会复用
        // 控制台通道已经格式化好的、带 ANSI 转义的缓存，with_ansi(false) 形同无效。
        layers.push(match config.format {
            LogFormat::Plain => Box::new(
                tracing_subscriber::fmt::layer()
                    .with_ansi(false)
                    .fmt_fields(PlainFileFields::default())
                    .with_timer(timer.clone())
                    .with_writer(Mutex::new(writer))
                    .with_filter(env_filter),
            ),
            LogFormat::Json => Box::new(
                tracing_subscriber::fmt::layer()
                    .json()
                    .with_ansi(false)
                    .with_timer(timer)
                    .with_writer(Mutex::new(writer))
                    .with_filter(env_filter),
            ),
        });
    }
    tracing_subscriber::registry()
        .with(layers)
        .try_init()
        .map_err(|error| format!("初始化日志失败: {error}"))?;
    tracing::info!(
        format = format_marker,
        timezone = %config.timezone,
        console = config.console_enabled,
        file = config.file_enabled,
        "日志初始化完成"
    );
    Ok(())
}

/// 启动后台归档与清理循环；无压缩需求且无总量上限时不启动。
pub fn spawn_log_maintenance(config: LoggingConfig) {
    if !config.file_enabled
        || (config.archive_after_days == 0 && config.max_total_size.as_bytes() == 0)
    {
        return;
    }
    let directory = config.directory.clone();
    let archive_after_days = config.archive_after_days;
    let max_total_size = config.max_total_size.as_bytes();
    let interval_ms = config.cleanup_interval_ms;
    let timezone = config.timezone.clone();
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_millis(interval_ms));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticker.tick().await;
            let directory = directory.clone();
            let timezone = timezone.clone();
            match tokio::task::spawn_blocking(move || {
                maintain(
                    &directory,
                    archive_after_days,
                    max_total_size,
                    today_in_zone(&timezone),
                    None,
                )
            })
            .await
            {
                Ok(Ok(count)) if count > 0 => tracing::info!(count, "日志归档与清理完成"),
                Ok(Ok(_)) => {}
                Ok(Err(error)) => tracing::warn!(%error, "日志归档与清理失败"),
                Err(error) => tracing::warn!(%error, "日志归档与清理任务异常退出"),
            }
        }
    });
}

#[derive(Debug)]
struct RotatingFileWriter {
    directory: PathBuf,
    active_path: PathBuf,
    file: Option<File>,
    date: NaiveDate,
    sequence: u32,
    written: u64,
    max_file_size: u64,
    archive_after_days: u64,
    max_total_size: u64,
    timezone: LogTimezone,
}

impl RotatingFileWriter {
    fn new(config: &LoggingConfig) -> io::Result<Self> {
        let date = today_in_zone(&config.timezone);
        let mut sequence = 0;
        loop {
            let path = log_path(&config.directory, date, sequence, false);
            if !path.exists() {
                let file = open_log_file(&path)?;
                let written = fs::metadata(&path)?.len();
                return Ok(Self {
                    directory: config.directory.clone(),
                    active_path: path,
                    file: Some(file),
                    date,
                    sequence,
                    written,
                    max_file_size: config.max_file_size.as_bytes(),
                    archive_after_days: config.archive_after_days,
                    max_total_size: config.max_total_size.as_bytes(),
                    timezone: config.timezone.clone(),
                });
            }
            sequence += 1;
        }
    }

    fn rotate_to(&mut self, date: NaiveDate, sequence: u32) -> io::Result<()> {
        self.file.take();
        maintain(
            &self.directory,
            self.archive_after_days,
            self.max_total_size,
            date,
            Some(&self.active_path),
        )?;
        let path = log_path(&self.directory, date, sequence, false);
        self.file = Some(open_log_file(&path)?);
        self.date = date;
        self.sequence = sequence;
        self.active_path = path;
        self.written = 0;
        Ok(())
    }
}

impl Write for RotatingFileWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let today = today_in_zone(&self.timezone);
        if today != self.date {
            self.rotate_to(today, 0)?;
        } else if self.max_file_size > 0
            && self.written > 0
            && self.written.saturating_add(buf.len() as u64) > self.max_file_size
        {
            self.rotate_to(today, self.sequence + 1)?;
        }
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "日志文件未打开"))?;
        file.write_all(buf)?;
        self.written = self.written.saturating_add(buf.len() as u64);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.file.as_mut() {
            Some(file) => file.flush(),
            None => Ok(()),
        }
    }
}

fn open_log_file(path: &Path) -> io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

fn log_path(directory: &Path, date: NaiveDate, sequence: u32, compressed: bool) -> PathBuf {
    let name = if sequence == 0 {
        format!("rsp-{date}.log")
    } else {
        format!("rsp-{date}.{sequence}.log")
    };
    let name = if compressed {
        format!("{name}.gz")
    } else {
        name
    };
    directory.join(name)
}

/// 从文件名解析日志日期，非日志文件或文件名非法时返回 None。
pub fn parse_log_date(name: &str) -> Option<NaiveDate> {
    let rest = name.strip_prefix("rsp-")?;
    let date_part = rest.get(..10)?;
    NaiveDate::parse_from_str(date_part, "%Y-%m-%d").ok()
}

fn is_compressed(name: &str) -> bool {
    name.ends_with(".log.gz")
}

fn is_log_file(name: &str) -> bool {
    parse_log_date(name).is_some() && (name.ends_with(".log") || is_compressed(name))
}

fn modified(path: &Path) -> SystemTime {
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .unwrap_or(UNIX_EPOCH)
}

/// 把超过天数的未压缩日志打包为 .gz，返回本次压缩文件数。
pub fn compress_expired(
    directory: &Path,
    archive_after_days: u64,
    today: NaiveDate,
) -> io::Result<usize> {
    if archive_after_days == 0 {
        return Ok(0);
    }
    let Some(cutoff) = today.checked_sub_signed(chrono::Duration::days(archive_after_days as i64))
    else {
        return Ok(0);
    };
    let mut count = 0;
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !is_log_file(&name) || is_compressed(&name) {
            continue;
        }
        let Some(date) = parse_log_date(&name) else {
            continue;
        };
        if date > cutoff {
            continue;
        }
        let source = entry.path();
        let target = directory.join(format!("{name}.gz"));
        if target.exists() {
            continue;
        }
        if fs::metadata(&source)?.len() == 0 {
            let _ = fs::remove_file(&source);
            continue;
        }
        let mut input = File::open(&source)?;
        let output = File::create(&target)?;
        let mut encoder = GzEncoder::new(output, Compression::default());
        io::copy(&mut input, &mut encoder)?;
        encoder.finish()?;
        let modified = modified(&source)
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let _ = File::open(&target).and_then(|file| {
            file.set_times(
                FileTimes::new()
                    .set_accessed(UNIX_EPOCH + modified)
                    .set_modified(UNIX_EPOCH + modified),
            )
        });
        fs::remove_file(&source)?;
        count += 1;
    }
    Ok(count)
}

/// 按修改时间升序清理日志，优先删除压缩包，返回删除文件数。
pub fn enforce_total_limit(
    directory: &Path,
    max_total_size: u64,
    active: Option<&Path>,
) -> io::Result<usize> {
    if max_total_size == 0 {
        return Ok(0);
    }
    let mut entries = Vec::new();
    let mut total = 0u64;
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !is_log_file(&name) {
            continue;
        }
        let path = entry.path();
        if active.is_some_and(|active| active == path) {
            continue;
        }
        let size = fs::metadata(&path)?.len();
        total = total.saturating_add(size);
        entries.push((modified(&path), is_compressed(&name), path));
    }
    if total <= max_total_size {
        return Ok(0);
    }
    // 时间升序；同一时刻优先删除压缩包。
    entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
    let mut removed = 0;
    for (_, _, path) in entries {
        if total <= max_total_size {
            break;
        }
        let size = fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(size);
            removed += 1;
        }
    }
    Ok(removed)
}

/// 一次完整的归档与清理；active 为当前写入中的文件，清理时跳过。
pub fn maintain(
    directory: &Path,
    archive_after_days: u64,
    max_total_size: u64,
    today: NaiveDate,
    active: Option<&Path>,
) -> io::Result<usize> {
    if !directory.exists() {
        return Ok(0);
    }
    let compressed = compress_expired(directory, archive_after_days, today)?;
    let removed = enforce_total_limit(directory, max_total_size, active)?;
    Ok(compressed + removed)
}

/// 日志文件条目，供「运行日志」接口列出。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogFileEntry {
    /// 文件名，形如 `rsp-2026-12-07.log`。
    pub name: String,
    /// 文件字节数。
    pub size_bytes: u64,
    /// 最后修改时间（UTC）；读取失败时为 None。
    pub modified_at: Option<DateTime<Utc>>,
    /// 是否为压缩归档（`.log.gz`）。
    pub compressed: bool,
}

/// 列出目录下的日志文件，按修改时间从新到旧排列。
///
/// 只接受 `rsp-YYYY-MM-DD[.N].log[.gz]` 命名的文件；目录不存在时返回空列表。
pub fn list_log_files(directory: &Path) -> io::Result<Vec<LogFileEntry>> {
    if !directory.exists() {
        return Ok(Vec::new());
    }
    let mut entries = Vec::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !is_log_file(&name) {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        entries.push(LogFileEntry {
            compressed: is_compressed(&name),
            size_bytes: meta.len(),
            modified_at: meta.modified().ok().map(DateTime::<Utc>::from),
            name,
        });
    }
    entries.sort_by(|left, right| {
        right
            .modified_at
            .cmp(&left.modified_at)
            .then_with(|| right.name.cmp(&left.name))
    });
    Ok(entries)
}

/// 读取日志文件末尾至多 `max_bytes` 字节。
///
/// 文件名必须先通过 `is_log_file` 白名单校验，避免路径穿越；压缩归档会先解压再取尾部。
/// 返回内容按 UTF-8 有损解码，跨多字节字符的截断不会报错，并剥离 ANSI 转义序列
/// （历史文件可能由早期版本写入，那时文件通道还没有独立的字段格式器）。
pub fn read_log_tail(directory: &Path, name: &str, max_bytes: usize) -> io::Result<String> {
    if !is_log_file(name) || name.contains(['/', '\\']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "日志文件名不合法",
        ));
    }
    let path = directory.join(name);
    if !path.is_file() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "日志文件不存在"));
    }
    let limit = max_bytes.max(1);
    if is_compressed(name) {
        let file = File::open(&path)?;
        let mut decoder = flate2::read::GzDecoder::new(file);
        return decode_tail(&mut decoder, limit);
    }
    let mut file = File::open(&path)?;
    let size = file.metadata()?.len();
    let start = size.saturating_sub(limit as u64);
    if start > 0 {
        file.seek(SeekFrom::Start(start))?;
    }
    let mut buffer = Vec::new();
    file.take(limit as u64).read_to_end(&mut buffer)?;
    Ok(strip_ansi(&buffer))
}

/// 边读边丢，只保留最后 `limit` 字节，避免把整份归档读进内存。
fn decode_tail(reader: &mut impl Read, limit: usize) -> io::Result<String> {
    let mut tail: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let read = reader.read(&mut chunk)?;
        if read == 0 {
            break;
        }
        tail.extend_from_slice(&chunk[..read]);
        if tail.len() > limit.saturating_mul(2) {
            let keep_from = tail.len() - limit;
            tail.drain(..keep_from);
        }
    }
    if tail.len() > limit {
        let keep_from = tail.len() - limit;
        tail.drain(..keep_from);
    }
    Ok(strip_ansi(&tail))
}

/// 剥离 ANSI 转义序列，并把剩余的字节按 UTF-8 有损解码。
///
/// 只处理 CSI（`ESC [ … final`）与 OSC（`ESC ] … BEL|ESC \\`）两类，足以覆盖
/// tracing 的 SGR 着色与常见的终端控制序列；读到文件尾部被截断的不完整序列直接丢弃。
/// 由于调用方只读末尾若干字节，开头可能落在某个序列中间（剩余 `0m` 这类残片），
/// 这里一并去掉。
fn strip_ansi(raw: &[u8]) -> String {
    const ESC: u8 = 0x1b;
    let mut output: Vec<u8> = Vec::with_capacity(raw.len());
    let mut index = 0usize;
    // 尾部截断可能正好切在某个 CSI 序列中间，留下形如 `[3m`、`0m` 的残片。
    // 只有确认整段里确实存在转义序列时才做这项猜测，避免把正常的 `0ms` 开头吃掉。
    if raw.contains(&ESC) && raw.first() != Some(&ESC) {
        let mut cursor = usize::from(raw.first() == Some(&b'['));
        let digits_start = cursor;
        while cursor < raw.len() && (raw[cursor].is_ascii_digit() || raw[cursor] == b';') {
            cursor += 1;
        }
        if cursor > digits_start && raw.get(cursor) == Some(&b'm') {
            index = cursor + 1;
        }
    }
    while index < raw.len() {
        if raw[index] != ESC {
            output.push(raw[index]);
            index += 1;
            continue;
        }
        let Some(&kind) = raw.get(index + 1) else {
            break;
        };
        match kind {
            b'[' => {
                let mut cursor = index + 2;
                while cursor < raw.len() && !(0x40..=0x7e).contains(&raw[cursor]) {
                    cursor += 1;
                }
                if cursor >= raw.len() {
                    break;
                }
                index = cursor + 1;
            }
            b']' => {
                let mut cursor = index + 2;
                loop {
                    if cursor >= raw.len() {
                        break;
                    }
                    if raw[cursor] == 0x07 {
                        cursor += 1;
                        break;
                    }
                    if raw[cursor] == ESC && raw.get(cursor + 1) == Some(&b'\\') {
                        cursor += 2;
                        break;
                    }
                    cursor += 1;
                }
                if cursor >= raw.len() {
                    break;
                }
                index = cursor;
            }
            _ => index += 2,
        }
    }
    String::from_utf8_lossy(&output).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> tempfile::TempDir {
        tempfile::tempdir().expect("临时目录应可创建")
    }

    #[test]
    fn parse_log_date_recognises_plain_and_compressed() {
        let day = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        assert_eq!(parse_log_date("rsp-2026-11-30.log"), Some(day));
        assert_eq!(parse_log_date("rsp-2026-11-30.2.log.gz"), Some(day));
        assert_eq!(parse_log_date("other-2026-11-30.log"), None);
        assert_eq!(parse_log_date("rsp-2026-13-01.log"), None);
    }

    #[test]
    fn compress_expired_skips_recent_and_empty_days() {
        let dir = setup();
        let old = log_path(
            dir.path(),
            NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
            0,
            false,
        );
        let recent = log_path(dir.path(), Local::now().date_naive(), 0, false);
        fs::write(&old, b"old log").unwrap();
        fs::write(&recent, b"recent log").unwrap();
        let count = compress_expired(
            dir.path(),
            15,
            NaiveDate::from_ymd_opt(2026, 11, 30).unwrap(),
        )
        .unwrap();
        assert_eq!(count, 1);
        assert!(!old.exists());
        assert!(dir.path().join("rsp-2026-01-01.log.gz").exists());
        assert!(recent.exists());
    }

    #[test]
    fn total_limit_removes_oldest_compressed_first() {
        let dir = setup();
        let base = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let mut paths = Vec::new();
        for (i, compressed) in [(0, true), (1, false), (2, false)] {
            let path = log_path(dir.path(), base, i, compressed);
            fs::write(&path, vec![b'x'; 10]).unwrap();
            let time = UNIX_EPOCH + Duration::from_secs(u64::from(i));
            File::open(&path)
                .unwrap()
                .set_times(FileTimes::new().set_modified(time))
                .unwrap();
            paths.push(path);
        }
        // 活跃文件被排除，仅 paths[0] 与 paths[1] 计入总量（各 10 字节）。
        let removed = enforce_total_limit(dir.path(), 15, Some(&paths[2])).unwrap();
        assert_eq!(removed, 1);
        assert!(!paths[0].exists(), "最旧的压缩包应优先删除");
        assert!(paths[1].exists() && paths[2].exists());
    }

    #[test]
    fn configured_timer_formats_beijing_time() {
        use tracing_subscriber::fmt::time::FormatTime;

        let timer = ConfiguredTimer {
            zone: "Asia/Shanghai".parse().unwrap(),
        };
        let mut buffer = String::new();
        timer
            .format_time(&mut tracing_subscriber::fmt::format::Writer::new(
                &mut buffer,
            ))
            .unwrap();
        let text = buffer;
        assert!(
            text.trim_end().contains("+08:00"),
            "时间戳应带北京时间偏移: {text}"
        );
    }

    #[test]
    fn configured_timer_formats_utc_offset() {
        use tracing_subscriber::fmt::time::FormatTime;

        let timer = ConfiguredTimer {
            zone: "+05:30".parse().unwrap(),
        };
        let mut buffer = String::new();
        timer
            .format_time(&mut tracing_subscriber::fmt::format::Writer::new(
                &mut buffer,
            ))
            .unwrap();
        let text = buffer;
        assert!(
            text.trim_end().contains("+05:30"),
            "时间戳应带固定偏移: {text}"
        );
    }

    #[test]
    fn writer_rolls_on_size() {
        let dir = setup();
        let config = LoggingConfig {
            directory: dir.path().to_path_buf(),
            max_file_size: rsp_config::ByteSize::from_bytes(8),
            ..LoggingConfig::default()
        };
        let mut writer = RotatingFileWriter::new(&config).unwrap();
        writer.write_all(b"12345678").unwrap();
        writer.write_all(b"abcdefgh").unwrap();
        writer.flush().unwrap();
        let today = today_in_zone(&config.timezone);
        assert_eq!(
            fs::read(log_path(dir.path(), today, 0, false)).unwrap(),
            b"12345678"
        );
        assert_eq!(
            fs::read(log_path(dir.path(), today, 1, false)).unwrap(),
            b"abcdefgh"
        );
    }

    #[test]
    fn list_log_files_skips_foreign_names() {
        let dir = setup();
        let day = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        fs::write(log_path(dir.path(), day, 0, false), b"plain").unwrap();
        fs::write(log_path(dir.path(), day, 1, true), b"gz").unwrap();
        fs::write(dir.path().join("notes.txt"), b"skip").unwrap();
        fs::create_dir(dir.path().join("rsp-2026-12-08.log")).unwrap();

        let entries = list_log_files(dir.path()).unwrap();
        let names: Vec<&str> = entries.iter().map(|item| item.name.as_str()).collect();
        assert_eq!(names.len(), 2);
        assert!(names.contains(&"rsp-2026-12-07.log"));
        assert!(names.contains(&"rsp-2026-12-07.1.log.gz"));
        let compressed = entries
            .iter()
            .find(|item| item.compressed)
            .expect("应识别压缩归档");
        assert_eq!(compressed.size_bytes, 2);
    }

    #[test]
    fn read_log_tail_returns_last_bytes() {
        let dir = setup();
        let day = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let path = log_path(dir.path(), day, 0, false);
        fs::write(&path, "0123456789").unwrap();
        let tail = read_log_tail(dir.path(), "rsp-2026-12-07.log", 4).unwrap();
        assert_eq!(tail, "6789");
        assert!(read_log_tail(dir.path(), "rsp-2026-12-07.log", 100).is_ok());
    }

    #[test]
    fn strip_ansi_removes_sgr_and_osc_sequences() {
        let raw = "request{\x1b[3mmethod\x1b[0m\x1b[2m=\x1b[0mGET} done";
        assert_eq!(strip_ansi(raw.as_bytes()), "request{method=GET} done");
        let title = "before\x1b]0;title\x07after";
        assert_eq!(strip_ansi(title.as_bytes()), "beforeafter");
        assert_eq!(strip_ansi(b"plain text"), "plain text");
        // 从序列中间截断时残留的 `[3m` 片段要被丢掉。
        assert_eq!(strip_ansi(b"[3mmethod\x1b[0m"), "method");
        // 不完整的序列（被 read_log_tail 的字节上限切断）直接丢弃。
        assert_eq!(strip_ansi(b"abc\x1b[3"), "abc");
    }

    #[test]
    fn file_layer_does_not_reuse_console_span_fields() {
        use std::io::Write as _;
        use std::sync::Arc;

        #[derive(Clone)]
        struct Sink(Arc<std::sync::Mutex<Vec<u8>>>);

        impl io::Write for Sink {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.0
                    .lock()
                    .expect("缓冲区锁不应中毒")
                    .extend_from_slice(buf);
                Ok(buf.len())
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        let console = Arc::new(std::sync::Mutex::new(Vec::new()));
        let file = Arc::new(std::sync::Mutex::new(Vec::new()));
        let console_sink = Sink(Arc::clone(&console));
        let file_sink = Sink(Arc::clone(&file));

        let subscriber = Registry::default()
            .with(
                tracing_subscriber::fmt::layer()
                    .with_ansi(true)
                    .with_writer(move || {
                        let mut sink = console_sink.clone();
                        let _ = sink.flush();
                        sink
                    })
                    .with_filter(tracing_subscriber::filter::filter_fn(|meta| {
                        meta.target().starts_with("rsp_infra::logging")
                    })),
            )
            .with(
                tracing_subscriber::fmt::layer()
                    .with_ansi(false)
                    .fmt_fields(PlainFileFields::default())
                    .with_writer(move || {
                        let mut sink = file_sink.clone();
                        let _ = sink.flush();
                        sink
                    })
                    .with_filter(tracing_subscriber::filter::filter_fn(|meta| {
                        meta.target().starts_with("rsp_infra::logging")
                    })),
            );

        tracing::subscriber::with_default(subscriber, || {
            let span = tracing::info_span!("request", method = "GET");
            let _guard = span.enter();
            tracing::info!("finished");
        });

        let console_text = String::from_utf8_lossy(&console.lock().unwrap()).into_owned();
        let file_text = String::from_utf8_lossy(&file.lock().unwrap()).into_owned();
        assert!(
            console_text.contains('\u{1b}'),
            "控制台通道应保留颜色: {console_text:?}"
        );
        assert!(
            !file_text.contains('\u{1b}'),
            "文件通道不应出现转义序列: {file_text:?}"
        );
        assert!(
            file_text.contains("request{method=\"GET\"}"),
            "文件应保留 span 字段: {file_text:?}"
        );
    }

    #[test]
    fn read_log_tail_strips_ansi_from_legacy_files() {
        let dir = setup();
        let day = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
        let path = log_path(dir.path(), day, 0, false);
        fs::write(
            &path,
            "INFO request{\x1b[3mmethod\x1b[0m\x1b[2m=\x1b[0mGET} finished\n",
        )
        .unwrap();
        let tail = read_log_tail(dir.path(), "rsp-2026-12-08.log", 4096).unwrap();
        assert_eq!(tail, "INFO request{method=GET} finished\n");
    }

    #[test]
    fn read_log_tail_reads_compressed_archives() {
        let dir = setup();
        let day = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();
        let plain = log_path(dir.path(), day, 0, false);
        fs::write(&plain, "line-1\nline-2\nline-3\n").unwrap();
        assert_eq!(
            compress_expired(dir.path(), 1, NaiveDate::from_ymd_opt(2026, 12, 7).unwrap()).unwrap(),
            1
        );
        assert!(!plain.exists());
        let tail = read_log_tail(dir.path(), "rsp-2026-12-06.log.gz", 128).unwrap();
        assert_eq!(tail, "line-1\nline-2\nline-3\n");
    }

    #[test]
    fn read_log_tail_rejects_path_traversal() {
        let dir = setup();
        assert!(read_log_tail(dir.path(), "../etc/passwd", 10).is_err());
        assert!(read_log_tail(dir.path(), "rsp-2026-12-07.log", 10).is_err());
    }
}
