import { describe, expect, it, vi } from 'vitest';
import { copyText, formatBytes, formatDate, formatDateTime, orDash, truncate } from './format';

describe('format', () => {
  it('formats byte sizes with readable units', () => {
    expect(formatBytes(null)).toBe('-');
    expect(formatBytes(undefined)).toBe('-');
    expect(formatBytes(0)).toBe('0 B');
    expect(formatBytes(1024)).toBe('1.0 KB');
    expect(formatBytes(1536)).toBe('1.5 KB');
    expect(formatBytes(100 * 1024)).toBe('100 KB');
    expect(formatBytes(1024 ** 3)).toBe('1.0 GB');
  });

  it('formats dates and placeholders', () => {
    expect(formatDateTime(null)).toBe('-');
    expect(formatDateTime('2026-12-17 09:05:00')).toBe('2026-12-17 09:05:00');
    expect(formatDateTime('not-a-date')).toBe('not-a-date');
    expect(formatDate('2026-12-17 09:05:00')).toBe('2026-12-17');
    expect(orDash('')).toBe('-');
    expect(orDash(0)).toBe('0');
    expect(truncate('abcdefghij', 4)).toBe('abcd…');
    expect(truncate('abc', 4)).toBe('abc');
    expect(truncate(null)).toBe('-');
  });

  it('reports clipboard failures without throwing', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal('navigator', { clipboard: { writeText } });
    await expect(copyText('hello')).resolves.toBe(true);
    expect(writeText).toHaveBeenCalledWith('hello');
    writeText.mockRejectedValue(new Error('denied'));
    await expect(copyText('hello')).resolves.toBe(false);
  });
});
