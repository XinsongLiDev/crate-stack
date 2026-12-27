//! 文件摘要：一次顺序读取同时得到字节数与 SHA-256。
//!
//! 存储写入、导入校验、导出登记与本地扫描都需要「读一遍文件算摘要」，
//! 各域曾各自实现过一份，缓冲大小从 64 KiB 到 1 MiB 不等。这里收口成一份：
//! 缓冲统一 1 MiB，写入路径用 [`HashingWriter`] 边写边算，避免落盘后再整读一遍。
//! 读取缓冲按线程复用，高频摘要计算不再每次分配 1 MiB 内存。

use std::cell::RefCell;
use std::fs::File;
use std::io::Write;
use std::path::Path;

use cratestack_common::AppError;
use sha2::{Digest, Sha256};

use super::io_error;

/// 顺序读取缓冲大小，1 MiB。
///
/// 摘要计算是 CPU 密集的，缓冲从 64 KiB 提到 1 MiB 后，read 系统调用次数
/// 下降一个数量级，单次顺序读的实际耗时主要落在 SHA-256 本身。
pub const DIGEST_BUFFER_SIZE: usize = 1024 * 1024;

thread_local! {
    /// 每线程复用一份 1 MiB 顺序读取缓冲；租约期间槽位为空，允许同线程嵌套调用
    /// 各自使用独立缓冲而不触发借用冲突。
    static DIGEST_BUFFER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// 1 MiB 摘要缓冲租约，离开作用域时归还当前线程复用槽。
struct DigestBuffer(Vec<u8>);

impl DigestBuffer {
    fn acquire() -> Self {
        let buffer = DIGEST_BUFFER.with(|slot| {
            let mut slot = slot.borrow_mut();
            if slot.len() == DIGEST_BUFFER_SIZE {
                std::mem::take(&mut *slot)
            } else {
                vec![0_u8; DIGEST_BUFFER_SIZE]
            }
        });
        Self(buffer)
    }
}

impl Drop for DigestBuffer {
    fn drop(&mut self) {
        let buffer = std::mem::take(&mut self.0);
        let _ = DIGEST_BUFFER.try_with(|slot| {
            let Ok(mut slot) = slot.try_borrow_mut() else {
                return;
            };
            if slot.is_empty() {
                *slot = buffer;
            }
        });
    }
}

/// 文件的字节数与 SHA-256。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDigest {
    /// 文件字节数。
    pub size: i64,
    /// 内容 SHA-256，小写十六进制。
    pub sha256: String,
}

/// 顺序读取整个文件，返回字节数与 SHA-256（小写十六进制）。
pub fn digest_file(path: &Path) -> Result<FileDigest, AppError> {
    let mut file = File::open(path).map_err(|error| io_error(path, error))?;
    let (_, size, sha256) =
        copy_with_digest(&mut file, std::io::sink()).map_err(|error| io_error(path, error))?;
    Ok(FileDigest { size, sha256 })
}

/// 按 [`DIGEST_BUFFER_SIZE`] 把 reader 全量搬运到 writer，同时统计字节数与 SHA-256。
///
/// 不用 `std::io::copy`：它的默认缓冲是 8 KiB，且对本函数的泛型组合没有特化，
/// 会把大文件的系统调用次数放大两个数量级。
pub fn copy_with_digest<R, W>(reader: &mut R, writer: W) -> std::io::Result<(W, i64, String)>
where
    R: std::io::Read + ?Sized,
    W: Write,
{
    let mut hashing = HashingWriter::new(writer);
    let mut lease = DigestBuffer::acquire();
    let buffer = &mut lease.0;
    loop {
        let read = reader.read(buffer)?;
        if read == 0 {
            break;
        }
        hashing.write_all(&buffer[..read])?;
    }
    Ok(hashing.finish())
}

/// 按 [`DIGEST_BUFFER_SIZE`] 把 reader 全量搬运到 writer，返回搬运的字节数。
///
/// 摘要已知时用这个，避免为已经算过的内容再付一次 SHA-256。
pub fn copy_stream<R, W>(reader: &mut R, writer: &mut W) -> std::io::Result<u64>
where
    R: std::io::Read + ?Sized,
    W: Write + ?Sized,
{
    let mut lease = DigestBuffer::acquire();
    let buffer = &mut lease.0;
    let mut total = 0_u64;
    loop {
        let read = reader.read(buffer)?;
        if read == 0 {
            break;
        }
        writer.write_all(&buffer[..read])?;
        let read = u64::try_from(read)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        total = total.checked_add(read).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, "读取字节数溢出")
        })?;
    }
    Ok(total)
}

/// 只取文件 SHA-256（小写十六进制）。
pub fn sha256_file(path: &Path) -> Result<String, AppError> {
    Ok(digest_file(path)?.sha256)
}

/// 边写边统计字节数与 SHA-256 的写入器。
///
/// 摘要只覆盖真正写成功的字节，因此内层写入器短写时不会把未落盘的内容计入。
/// [`HashingWriter::finish`] 只交还内层写入器与统计结果，刷盘与 fsync 由调用方决定：
/// 导出要先 flush 再 fsync，存储写入则可能根本不开 fsync。
pub struct HashingWriter<W: Write> {
    inner: W,
    hasher: Sha256,
    size: i64,
}

impl<W: Write> HashingWriter<W> {
    /// 包装内层写入器。
    pub fn new(inner: W) -> Self {
        Self {
            inner,
            hasher: Sha256::new(),
            size: 0,
        }
    }

    /// 已写入的字节数。
    pub fn size(&self) -> i64 {
        self.size
    }

    /// 内层写入器的只读引用。
    pub fn inner(&self) -> &W {
        &self.inner
    }

    /// 内层写入器的可变引用。
    ///
    /// 需要在内层做 seek 等非写入操作时使用；调用方必须自行保证回退定位后
    /// 不再依赖已累积的摘要（[HashingWriter::finish] 不会感知回退）。
    pub fn inner_mut(&mut self) -> &mut W {
        &mut self.inner
    }

    /// 结束写入，返回内层写入器、字节数与 SHA-256。
    pub fn finish(self) -> (W, i64, String) {
        let sha256 = hex::encode(self.hasher.finalize());
        (self.inner, self.size, sha256)
    }
}

impl<W: Write> Write for HashingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let max_increment = i64::try_from(buf.len())
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        self.size.checked_add(max_increment).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, "写入字节数溢出")
        })?;
        let written = self.inner.write(buf)?;
        self.hasher.update(&buf[..written]);
        let written_i64 = i64::try_from(written)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        self.size += written_i64;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const HELLO_SHA256: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

    #[test]
    fn digest_file_reports_size_and_sha256() {
        let dir = std::env::temp_dir().join(format!(
            "cratestack-digest-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).expect("创建临时目录失败");
        let path = dir.join("hello.bin");
        std::fs::write(&path, b"hello").expect("写入失败");
        let digest = digest_file(&path).expect("计算摘要失败");
        assert_eq!(digest.size, 5);
        assert_eq!(digest.sha256, HELLO_SHA256);
        assert_eq!(sha256_file(&path).expect("计算摘要失败"), HELLO_SHA256);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hashing_writer_matches_in_memory_digest() {
        let mut writer = HashingWriter::new(Cursor::new(Vec::new()));
        writer.write_all(b"hel").expect("写入失败");
        writer.write_all(b"lo").expect("写入失败");
        let (inner, size, sha256) = writer.finish();
        assert_eq!(size, 5);
        assert_eq!(sha256, HELLO_SHA256);
        assert_eq!(inner.into_inner(), b"hello".to_vec());
    }

    #[test]
    fn missing_file_is_internal_error() {
        let error = sha256_file(Path::new("definitely-missing-file.bin")).expect_err("应失败");
        assert_eq!(error.code(), cratestack_common::ErrorCode::InternalError);
    }

    #[test]
    fn digest_buffer_is_reused_between_calls() {
        let first = DigestBuffer::acquire();
        let pointer = first.0.as_ptr();
        assert_eq!(first.0.len(), DIGEST_BUFFER_SIZE);
        drop(first);

        let second = DigestBuffer::acquire();
        assert_eq!(second.0.as_ptr(), pointer, "同一线程应复用已归还的缓冲");
        assert_eq!(second.0.len(), DIGEST_BUFFER_SIZE);
    }
}
