import { describe, expect, it } from 'vitest';
import { isApiResult } from './apiResult';

describe('isApiResult', () => {
  it('accepts a complete unified response wrapper', () => {
    expect(
      isApiResult({ code: 'OK', message: '操作成功', requestId: 'req-1', timestamp: '2026-01-01T00:00:00Z', data: { id: 1 } })
    ).toBe(true);
  });

  it('rejects protocol payloads with overlapping field names', () => {
    expect(isApiResult({ errors: [{ detail: 'not found' }] })).toBe(false);
    expect(isApiResult({ code: 'OK', data: {} })).toBe(false);
    expect(isApiResult({ code: 'OK', message: 'ok', requestId: 'req-1' })).toBe(false);
    expect(isApiResult(null)).toBe(false);
  });

  it('rejects numeric or non-object bodies', () => {
    expect(isApiResult('OK')).toBe(false);
    expect(isApiResult(42)).toBe(false);
  });
});
