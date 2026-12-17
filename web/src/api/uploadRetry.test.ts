import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  DEFAULT_RETRY_LIMIT,
  DEFAULT_UPLOAD_CONCURRENCY,
  isRetryable,
  retryChunk,
  runConcurrently
} from './uploadRetry';

describe('uploadRetry', () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it('exposes shared retry and concurrency defaults', () => {
    expect(DEFAULT_UPLOAD_CONCURRENCY).toBe(3);
    expect(DEFAULT_RETRY_LIMIT).toBe(3);
  });

  it('retries network and transient HTTP errors only', () => {
    expect(isRetryable(new Error('network'))).toBe(true);
    expect(isRetryable({ response: { status: 408 } })).toBe(true);
    expect(isRetryable({ response: { status: 429 } })).toBe(true);
    expect(isRetryable({ response: { status: 500 } })).toBe(true);
    expect(isRetryable({ response: { status: 503 } })).toBe(true);
    expect(isRetryable({ response: { status: 400 } })).toBe(false);
    expect(isRetryable({ response: { status: 404 } })).toBe(false);
  });

  it('retries transient failures with backoff until success', async () => {
    vi.useFakeTimers();
    const attempts: number[] = [];
    const promise = retryChunk(
      2,
      async () => {
        attempts.push(1);
        if (attempts.length === 1) {
          throw { response: { status: 503 } };
        }
        return 'uploaded';
      },
      { retryLimit: 1, onRetry: (index, attempt) => attempts.push(index * 10 + attempt) }
    );
    await vi.advanceTimersByTimeAsync(2000);
    await expect(promise).resolves.toBe('uploaded');
    expect(attempts).toEqual([1, 21, 1]);
  });

  it('does not retry aborted uploads', async () => {
    const controller = new AbortController();
    controller.abort();
    await expect(retryChunk(0, async () => 'ok', { signal: controller.signal })).rejects.toMatchObject({
      name: 'AbortError'
    });
  });

  it('runs tasks with a shared cursor and bounded concurrency', async () => {
    const items = Array.from({ length: 7 }, (_, index) => index);
    const seen: number[] = [];
    let active = 0;
    let maxActive = 0;
    await runConcurrently(items, 2, async (item) => {
      active += 1;
      maxActive = Math.max(maxActive, active);
      seen.push(item);
      await Promise.resolve();
      active -= 1;
    });
    expect(seen.sort((a, b) => a - b)).toEqual(items);
    expect(maxActive).toBeLessThanOrEqual(2);
    await expect(runConcurrently([], 3, async () => undefined)).resolves.toBeUndefined();
  });
});
