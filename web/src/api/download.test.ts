import { describe, expect, it } from 'vitest';
import { buildDownloadHeaders, downloadRequestHasJsonBody } from './download';

describe('download headers', () => {
  it('FormData 请求不写 JSON Content-Type，交给浏览器生成 boundary', () => {
    const request = { data: { ignored: true }, formData: new FormData() };
    expect(downloadRequestHasJsonBody(request)).toBe(false);
    const headers = buildDownloadHeaders(undefined, downloadRequestHasJsonBody(request));
    expect(headers['Content-Type']).toBeUndefined();
    expect(headers['X-Request-Id']).toBeTruthy();
  });

  it('JSON 请求体默认写 application/json，并保留显式请求头', () => {
    const request = { data: { name: 'demo' } };
    expect(downloadRequestHasJsonBody(request)).toBe(true);
    expect(buildDownloadHeaders(undefined, true)['Content-Type']).toBe('application/json');
    const custom = { 'Content-Type': 'application/custom' };
    expect(buildDownloadHeaders({ headers: custom }, true)['Content-Type']).toBeUndefined();
    expect({ ...buildDownloadHeaders({ headers: custom }, true), ...custom }['Content-Type']).toBe(
      'application/custom'
    );
  });

  it('仅 formData 时不设置 Content-Type 且透传 rawAuthorization', () => {
    const headers = buildDownloadHeaders({ rawAuthorization: 'token' }, false);
    expect(headers.Authorization).toBe('token');
    expect(headers['Content-Type']).toBeUndefined();
  });
});
