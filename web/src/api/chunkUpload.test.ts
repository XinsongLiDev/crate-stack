import { beforeEach, describe, expect, it, vi } from 'vitest';
import { get, post, upload } from './http';
import { translate } from '@/i18n';
import { uploadFileInChunks } from './chunkUpload';

vi.mock('./http', () => ({
  get: vi.fn(),
  post: vi.fn(),
  upload: vi.fn()
}));

const mockedGet = vi.mocked(get);
const mockedPost = vi.mocked(post);
const mockedUpload = vi.mocked(upload);

function session(overrides: Record<string, unknown> = {}) {
  return {
    uploadId: 'upload-1',
    fileName: 'bundle.zip',
    totalSize: 4,
    chunkSize: 2,
    totalChunks: 2,
    uploadedChunks: [],
    uploadedBytes: 0,
    completed: false,
    ...overrides
  };
}

describe('uploadFileInChunks resume guards', () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it('rejects a resume session bound to another file name before uploading', async () => {
    mockedGet.mockResolvedValueOnce(session({ fileName: 'other.zip' }));
    const file = new File(['abcd'], 'bundle.zip');
    await expect(uploadFileInChunks(file, {}, { existingUploadId: 'upload-1' })).rejects.toThrow(
      translate('common.upload.resumeFileMismatch')
    );
    expect(mockedUpload).not.toHaveBeenCalled();
    expect(mockedPost).not.toHaveBeenCalled();
  });

  it('rejects a resume session bound to another total size before uploading', async () => {
    mockedGet.mockResolvedValueOnce(session({ totalSize: 8 }));
    const file = new File(['abcd'], 'bundle.zip');
    await expect(uploadFileInChunks(file, {}, { existingUploadId: 'upload-1' })).rejects.toThrow(
      translate('common.upload.resumeMismatch')
    );
    expect(mockedUpload).not.toHaveBeenCalled();
    expect(mockedPost).not.toHaveBeenCalled();
  });

  it('uploads missing chunks with the original file name prefix and completes once', async () => {
    mockedGet.mockResolvedValueOnce(session({ uploadedChunks: [1], uploadedBytes: 2 }));
    mockedUpload.mockResolvedValue(undefined);
    mockedPost.mockResolvedValue({ id: 9 });
    const file = new File(['abcd'], 'bundle.zip');

    await uploadFileInChunks(file, {}, { existingUploadId: 'upload-1' });

    expect(mockedUpload).toHaveBeenCalledTimes(1);
    const [url, form] = mockedUpload.mock.calls[0] ?? [];
    expect(url).toBe('/chunk-uploads/upload-1/chunks/0');
    const uploaded = (form as FormData).get('file') as File;
    expect(uploaded.name).toBe('bundle.zip.part0');
    expect(uploaded.size).toBe(2);
    expect(mockedPost).toHaveBeenCalledTimes(1);
    expect(mockedPost.mock.calls[0]?.[0]).toBe('/chunk-uploads/upload-1/complete');
  });
});
