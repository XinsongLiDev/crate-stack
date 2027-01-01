//! 文件日志：按自然日切分、单文件大小滚动、超期 gzip 归档与总量清理。
//!
//! 文件名约定：cratestack-YYYY-MM-DD.log，同一天内超出大小上限时滚动为
//! cratestack-YYYY-MM-DD.N.log（N 从 1 递增）；压缩后追加 .gz。
//! 没有日志数据的日期不会产生任何文件，自然也不会产生归档。

use std::fs::{self, File, FileTimes, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use std::str::FromStr as _;

use chrono::{DateTime, FixedOffset, Local, NaiveDate, Utc};
use chrono_tz::Tz as IanaTimeZone;
use cratestack_config::model::parse_fixed_offset;
use cratestack_config::{LogTimezone, LoggingConfig};
use flate2::Compression;
use flate2::write::GzEncoder;
use tracing_subscriber::Layer as _;
use tracing_subscriber::Registry;
use tracing_subscriber::field::MakeVisitor;
use tracing_subscriber::fmt::format::{DefaultFields, DefaultVisitor, Writer};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use utoipa::ToSchema;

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
        value => parse_fixed_offset(value),
    };
    if let Some(seconds) = offset {
        // east_opt 只在 |秒| ≥ 86400 时返回 None；parse_fixed_offset 已把小时限制在 23 以内，
        // 这里仍然兜底到 UTC，避免运行时路径上的 unwrap 在配置异常时 panic。
        return match FixedOffset::east_opt(seconds) {
            Some(fixed) => Local::now().with_timezone(&fixed),
            None => Local::now().with_timezone(&Utc).fixed_offset(),
        };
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

type BoxedLayer = Box<dyn tracing_subscriber::Layer<Registry> + Send + Sync>;

/// 压缩日志临时文件序号，避免同进程内并发压缩使用同一路径。
static TEMP_FILE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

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
    let format_marker = if config.format.is_json() {
        "json"
    } else {
        "plain"
    };
    // 过滤器必须逐层挂载：把 EnvFilter 当独立层放进 Vec 时，Vec 的 enabled 取「任一层放行」，
    // 过滤会被旁路（RUST_LOG=off 仍会输出）。
    let mut layers: Vec<BoxedLayer> = Vec::with_capacity(2);
    if config.console_enabled {
        layers.push(if config.format.is_json() {
            Box::new(
                tracing_subscriber::fmt::layer()
                    .json()
                    .with_timer(timer.clone())
                    .with_writer(io::stdout)
                    .with_filter(env_filter.clone()),
            )
        } else {
            Box::new(
                tracing_subscriber::fmt::layer()
                    .with_timer(timer.clone())
                    .with_writer(io::stdout)
                    .with_filter(env_filter.clone()),
            )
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
        let writer = AsyncFileWriter::new(writer)?;
        // 文件通道必须自己持有 FormatFields 类型（PlainFileFields），否则 span 字段会复用
        // 控制台通道已经格式化好的、带 ANSI 转义的缓存，with_ansi(false) 形同无效。
        layers.push(if config.format.is_json() {
            Box::new(
                tracing_subscriber::fmt::layer()
                    .json()
                    .with_ansi(false)
                    .with_timer(timer)
                    .with_writer(writer)
                    .with_filter(env_filter),
            )
        } else {
            Box::new(
                tracing_subscriber::fmt::layer()
                    .with_ansi(false)
                    .fmt_fields(PlainFileFields::default())
                    .with_timer(timer.clone())
                    .with_writer(writer)
                    .with_filter(env_filter),
            )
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

/// 文件日志的异步写入前端。
///
/// tracing 事件在调用线程上只做格式化与入队，实际写盘、按日/按大小滚动与
/// flush 全部由专用后台线程完成，避免日志量突增时把 async 线程阻塞在同步
/// 磁盘 IO 或滚动维护上。队列有界且写入端只做 try_send：队列写满时丢弃当前
/// 日志并计数，绝不阻塞业务流程，也不会无界占用内存。
struct AsyncFileWriter {
    sender: Option<SyncSender<Vec<u8>>>,
    dropped: std::sync::atomic::AtomicU64,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl std::fmt::Debug for AsyncFileWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AsyncFileWriter")
            .field("queue_capacity", &AsyncFileWriter::QUEUE_CAPACITY)
            .finish()
    }
}

impl AsyncFileWriter {
    /// 后台队列容量，按日志行数计。
    const QUEUE_CAPACITY: usize = 16 * 1024;

    /// 启动专用写盘线程；线程启动失败时返回错误，调用方据此关闭文件日志。
    fn new(writer: RotatingFileWriter) -> io::Result<Self> {
        let (sender, receiver) = mpsc::sync_channel::<Vec<u8>>(Self::QUEUE_CAPACITY);
        let worker = thread::Builder::new()
            .name("cratestack-log-writer".to_string())
            .spawn(move || writer_loop(writer, receiver))
            .map_err(io::Error::other)?;
        Ok(Self {
            sender: Some(sender),
            dropped: std::sync::atomic::AtomicU64::new(0),
            worker: Some(worker),
        })
    }

    /// 非阻塞入队；队列满时丢弃并计数，绝不让调用方等待磁盘。
    fn enqueue(&self, line: Vec<u8>) -> io::Result<()> {
        let Some(sender) = self.sender.as_ref() else {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "日志写盘线程已退出",
            ));
        };
        match sender.try_send(line) {
            Ok(()) => {
                if self.dropped.swap(0, std::sync::atomic::Ordering::Relaxed) > 0 {
                    tracing::warn!("日志队列曾满，部分日志已丢弃");
                }
                Ok(())
            }
            Err(mpsc::TrySendError::Full(_)) => {
                self.dropped
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Err(io::Error::new(io::ErrorKind::WouldBlock, "日志队列已满"))
            }
            Err(mpsc::TrySendError::Disconnected(_)) => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "日志写盘线程已退出",
            )),
        }
    }
}

impl Drop for AsyncFileWriter {
    fn drop(&mut self) {
        // 先关闭发送端，写线程排空队列并 flush 后退出；join 保证析构返回时日志已经落盘。
        self.sender.take();
        if let Some(worker) = self.worker.take()
            && worker.join().is_err()
        {
            tracing::warn!("日志写盘线程异常退出");
        }
    }
}

/// 后台写线程：阻塞等待队列中的完整日志行，按批写入并每批 flush 一次。
fn writer_loop(mut writer: RotatingFileWriter, receiver: mpsc::Receiver<Vec<u8>>) {
    const MAX_BATCH_BYTES: usize = 256 * 1024;
    let mut batch: Vec<Vec<u8>> = Vec::new();
    let mut reported_failure = false;
    while let Ok(first) = receiver.recv() {
        let mut batched_bytes = first.len();
        batch.push(first);
        while batched_bytes < MAX_BATCH_BYTES {
            match receiver.try_recv() {
                Ok(line) => {
                    batched_bytes += line.len();
                    batch.push(line);
                }
                Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => break,
            }
        }
        let mut failed = false;
        for line in &batch {
            if let Err(error) = writer.write_all(line) {
                // 写失败时不要把失败日志再写回同一个失败的文件，否则会自激循环；
                // 只在失败状态首次出现时报告，成功写入后恢复报告能力。
                if !reported_failure {
                    tracing::warn!(%error, "写入日志文件失败");
                    reported_failure = true;
                }
                failed = true;
                break;
            }
            reported_failure = false;
        }
        if !failed
            && let Err(error) = writer.flush()
            && !reported_failure
        {
            tracing::warn!(%error, "刷新日志文件失败");
            reported_failure = true;
        }
        batch.clear();
    }
    // 所有前端句柄释放后把剩余缓冲落盘，避免进程退出前最后一批日志丢失。
    if let Err(error) = writer.flush()
        && !reported_failure
    {
        tracing::warn!(%error, "刷新日志文件失败");
    }
}

/// tracing-subscriber 的逐事件写入端：按行切分后交给后台队列。
///
/// 单个事件的格式化结果总以换行结尾，这里仍然按行切分，避免多条日志拼接时
/// 顺序错乱；未以换行结尾的残余字节留在本 guard 内，随事件结束丢弃。
struct AsyncFileWriterGuard<'a> {
    writer: &'a AsyncFileWriter,
    buffer: Vec<u8>,
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for AsyncFileWriter {
    type Writer = AsyncFileWriterGuard<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        AsyncFileWriterGuard {
            writer: self,
            buffer: Vec::new(),
        }
    }
}

impl io::Write for AsyncFileWriterGuard<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.buffer.extend_from_slice(buf);
        self.flush_lines()?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flush_lines()
    }
}

impl AsyncFileWriterGuard<'_> {
    fn flush_lines(&mut self) -> io::Result<()> {
        let mut start = 0;
        while let Some(offset) = self.buffer[start..].iter().position(|byte| *byte == b'\n') {
            let end = start + offset + 1;
            let line = self.buffer[start..end].to_vec();
            let result = self.writer.enqueue(line);
            start = end;
            if let Err(error) = result {
                // 失败行同样移出缓冲，避免下一次 write 重复入队此前已成功入队的行。
                self.buffer.drain(..start);
                return Err(error);
            }
        }
        if start > 0 {
            self.buffer.drain(..start);
        }
        Ok(())
    }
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
        maintain(
            &self.directory,
            self.archive_after_days,
            self.max_total_size,
            date,
            Some(&self.active_path),
        )?;
        let path = log_path(&self.directory, date, sequence, false);
        // 先打开新文件再替换句柄；维护或打开失败时旧文件句柄保持可用，文件日志不会永久失效。
        let file = open_log_file(&path)?;
        self.file = Some(file);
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
            && self
                .written
                .saturating_add(u64::try_from(buf.len()).unwrap_or(u64::MAX))
                > self.max_file_size
        {
            self.rotate_to(today, self.sequence + 1)?;
        }
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "日志文件未打开"))?;
        file.write_all(buf)?;
        self.written = self
            .written
            .saturating_add(u64::try_from(buf.len()).unwrap_or(u64::MAX));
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
        format!("cratestack-{date}.log")
    } else {
        format!("cratestack-{date}.{sequence}.log")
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
    let rest = name.strip_prefix("cratestack-")?;
    let date_part = rest.get(..10)?;
    NaiveDate::parse_from_str(date_part, "%Y-%m-%d").ok()
}

fn is_compressed(name: &str) -> bool {
    name.ends_with(".log.gz")
}

fn is_log_file(name: &str) -> bool {
    parse_log_date(name).is_some() && (name.ends_with(".log") || is_compressed(name))
}

/// 取指定日期最新的未压缩日志路径，作为活跃文件的兜底保护对象。
fn active_log_path(directory: &Path, date: NaiveDate) -> Option<PathBuf> {
    let prefix = format!("cratestack-{date}");
    let mut best: Option<(u32, PathBuf)> = None;
    for entry in fs::read_dir(directory).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(rest) = name.strip_prefix(&prefix) else {
            continue;
        };
        let sequence = if rest == ".log" {
            0
        } else {
            let Some(middle) = rest
                .strip_prefix('.')
                .and_then(|value| value.strip_suffix(".log"))
            else {
                continue;
            };
            match middle.parse::<u32>() {
                Ok(sequence) => sequence,
                Err(_) => continue,
            }
        };
        if best.as_ref().is_none_or(|(current, _)| sequence > *current) {
            best = Some((sequence, entry.path()));
        }
    }
    best.map(|(_, path)| path)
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
    let Ok(archive_after_days) = i64::try_from(archive_after_days) else {
        return Ok(0);
    };
    let Some(cutoff) = today.checked_sub_signed(chrono::Duration::days(archive_after_days)) else {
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
        let source_metadata = match fs::metadata(&source) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        if source_metadata.len() == 0 {
            if let Err(error) = fs::remove_file(&source) {
                tracing::warn!(path = %source.display(), error = %error, "清理空日志文件失败");
            }
            continue;
        }
        // 先写入同目录唯一临时文件，完成后再原子重命名，避免并发压缩相互截断或留下半截 .gz。
        let temp = directory.join(format!(
            ".{name}.gz.tmp-{}-{}",
            std::process::id(),
            TEMP_FILE_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let compressed = (|| -> io::Result<()> {
            let mut input = File::open(&source)?;
            let output = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)?;
            let mut encoder = GzEncoder::new(output, Compression::default());
            io::copy(&mut input, &mut encoder)?;
            encoder.finish()?;
            Ok(())
        })();
        if let Err(error) = compressed {
            let _ = fs::remove_file(&temp);
            return Err(error);
        }
        let modified = modified(&source)
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        if let Err(error) = OpenOptions::new().write(true).open(&temp).and_then(|file| {
            file.set_times(
                FileTimes::new()
                    .set_accessed(UNIX_EPOCH + modified)
                    .set_modified(UNIX_EPOCH + modified),
            )
        }) {
            tracing::warn!(path = %target.display(), error = %error, "设置压缩日志文件时间失败");
        }
        if let Err(error) = fs::rename(&temp, &target) {
            let _ = fs::remove_file(&temp);
            if target.exists() {
                continue;
            }
            return Err(error);
        }
        match fs::remove_file(&source) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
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
    let active_path = active
        .map(Path::to_path_buf)
        .or_else(|| active_log_path(directory, today));
    let compressed = compress_expired(directory, archive_after_days, today)?;
    let removed = enforce_total_limit(directory, max_total_size, active_path.as_deref())?;
    Ok(compressed + removed)
}

/// 日志文件条目，供「运行日志」接口列出。
#[derive(ToSchema, Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogFileEntry {
    /// 文件名，形如 `cratestack-2026-12-07.log`。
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
/// 只接受 `cratestack-YYYY-MM-DD[.N].log[.gz]` 命名的文件；目录不存在时返回空列表。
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
/// 返回内容按 UTF-8 有损解码，跨多字节字符的截断不会报错。文件通道始终以纯文本写入
/// （`with_ansi(false)` + 独立的字段格式器），因此读取侧不再做转义序列剥离。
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
    let limit_u64 = u64::try_from(limit).unwrap_or(u64::MAX);
    let start = size.saturating_sub(limit_u64);
    if start > 0 {
        file.seek(SeekFrom::Start(start))?;
    }
    let mut buffer = Vec::new();
    file.take(limit_u64).read_to_end(&mut buffer)?;
    Ok(String::from_utf8_lossy(&buffer).into_owned())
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
    Ok(String::from_utf8_lossy(&tail).into_owned())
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
        assert_eq!(parse_log_date("cratestack-2026-11-30.log"), Some(day));
        assert_eq!(parse_log_date("cratestack-2026-11-30.2.log.gz"), Some(day));
        assert_eq!(parse_log_date("other-2026-11-30.log"), None);
        assert_eq!(parse_log_date("cratestack-2026-13-01.log"), None);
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
        assert!(dir.path().join("cratestack-2026-01-01.log.gz").exists());
        assert!(recent.exists());
        let leftover: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".tmp-"))
            .collect();
        assert!(leftover.is_empty(), "压缩不得留下临时文件: {leftover:?}");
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
            OpenOptions::new()
                .write(true)
                .open(&path)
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
            max_file_size: cratestack_config::ByteSize::from_bytes(8),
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
    fn rotate_failure_keeps_existing_file_handle() {
        let dir = setup();
        let config = LoggingConfig {
            directory: dir.path().to_path_buf(),
            max_file_size: cratestack_config::ByteSize::from_bytes(8),
            ..LoggingConfig::default()
        };
        let mut writer = RotatingFileWriter::new(&config).unwrap();
        writer.write_all(b"12345678").unwrap();
        let today = today_in_zone(&config.timezone);
        let next = log_path(dir.path(), today, 1, false);
        fs::create_dir(&next).unwrap();
        assert!(writer.write_all(b"abcdefgh").is_err());
        writer.flush().unwrap();
        assert_eq!(
            fs::read(log_path(dir.path(), today, 0, false)).unwrap(),
            b"12345678"
        );
        fs::remove_dir(&next).unwrap();
        writer.write_all(b"abcdefgh").unwrap();
        writer.flush().unwrap();
        assert_eq!(fs::read(next).unwrap(), b"abcdefgh");
    }

    #[test]
    fn maintain_protects_latest_log_when_active_is_unknown() {
        let dir = setup();
        let today = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let older = log_path(dir.path(), today, 0, false);
        let active = log_path(dir.path(), today, 1, false);
        fs::write(&older, vec![b'x'; 10]).unwrap();
        fs::write(&active, vec![b'y'; 10]).unwrap();
        OpenOptions::new()
            .write(true)
            .open(&older)
            .unwrap()
            .set_times(FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(1)))
            .unwrap();
        OpenOptions::new()
            .write(true)
            .open(&active)
            .unwrap()
            .set_times(FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(2)))
            .unwrap();
        maintain(dir.path(), 0, 5, today, None).unwrap();
        assert!(!older.exists(), "旧日志应按总量限制清理");
        assert!(
            active.exists(),
            "当日最新日志在未显式传入 active 时应受保护"
        );
    }

    #[test]
    fn list_log_files_skips_foreign_names() {
        let dir = setup();
        let day = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        fs::write(log_path(dir.path(), day, 0, false), b"plain").unwrap();
        fs::write(log_path(dir.path(), day, 1, true), b"gz").unwrap();
        fs::write(dir.path().join("notes.txt"), b"skip").unwrap();
        fs::create_dir(dir.path().join("cratestack-2026-12-08.log")).unwrap();

        let entries = list_log_files(dir.path()).unwrap();
        let names: Vec<&str> = entries.iter().map(|item| item.name.as_str()).collect();
        assert_eq!(names.len(), 2);
        assert!(names.contains(&"cratestack-2026-12-07.log"));
        assert!(names.contains(&"cratestack-2026-12-07.1.log.gz"));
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
        let tail = read_log_tail(dir.path(), "cratestack-2026-12-07.log", 4).unwrap();
        assert_eq!(tail, "6789");
        assert!(read_log_tail(dir.path(), "cratestack-2026-12-07.log", 100).is_ok());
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
                        meta.target().starts_with("cratestack_infra::logging")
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
                        meta.target().starts_with("cratestack_infra::logging")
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
        let tail = read_log_tail(dir.path(), "cratestack-2026-12-06.log.gz", 128).unwrap();
        assert_eq!(tail, "line-1\nline-2\nline-3\n");
    }

    #[test]
    fn read_log_tail_rejects_path_traversal() {
        let dir = setup();
        assert!(read_log_tail(dir.path(), "../etc/passwd", 10).is_err());
        assert!(read_log_tail(dir.path(), "cratestack-2026-12-07.log", 10).is_err());
    }

    #[test]
    fn async_writer_flushes_lines_on_drop() {
        let dir = setup();
        let config = LoggingConfig {
            directory: dir.path().to_path_buf(),
            ..LoggingConfig::default()
        };
        let writer = RotatingFileWriter::new(&config).unwrap();
        let async_writer = AsyncFileWriter::new(writer).unwrap();
        let mut guard = tracing_subscriber::fmt::MakeWriter::make_writer(&async_writer);
        guard.write_all(b"line-1\nline-2\n").unwrap();
        drop(guard);
        drop(async_writer);
        let today = today_in_zone(&config.timezone);
        let path = log_path(dir.path(), today, 0, false);
        let content = fs::read_to_string(&path).expect("析构返回后日志应已落盘");
        assert!(content.contains("line-1\n"));
        assert!(content.contains("line-2\n"));
    }

    #[test]
    fn async_writer_drops_when_queue_is_full() {
        let (sender, _receiver) = mpsc::sync_channel::<Vec<u8>>(1);
        let writer = AsyncFileWriter {
            sender: Some(sender),
            dropped: std::sync::atomic::AtomicU64::new(0),
            worker: None,
        };
        writer
            .enqueue(b"first\n".to_vec())
            .expect("首个日志行应入队");
        let error = writer
            .enqueue(b"second\n".to_vec())
            .expect_err("队列已满应拒绝");
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(writer.dropped.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    #[test]
    fn flush_lines_does_not_requeue_after_queue_full() {
        let (sender, receiver) = mpsc::sync_channel::<Vec<u8>>(2);
        let writer = AsyncFileWriter {
            sender: Some(sender),
            dropped: std::sync::atomic::AtomicU64::new(0),
            worker: None,
        };
        let mut guard = tracing_subscriber::fmt::MakeWriter::make_writer(&writer);
        let error = guard
            .write_all(b"one\ntwo\nthree\nfour\n")
            .expect_err("队列满时应返回错误");
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(receiver.try_recv().unwrap(), b"one\n".to_vec());
        assert_eq!(receiver.try_recv().unwrap(), b"two\n".to_vec());
        assert!(receiver.try_recv().is_err(), "已入队行不得重复入队");
        guard.flush().unwrap();
        assert_eq!(receiver.try_recv().unwrap(), b"four\n".to_vec());
    }
}
