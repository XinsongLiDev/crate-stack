import { get, post, upload } from './http';
import { saveDownload } from './download';
import type {
  RustupMultiVolumeUploadSessionResponse,
  RustupRepositoryExportSelection,
  RustupRepositoryImportSelection,
  RustupRepositoryMultiVolumeExportResponse,
  RustupSnapshotImportResponse
} from './types';

/** 创建多卷导入会话。 */
export function createRustupImportSession(repositoryCode: string): Promise<RustupMultiVolumeUploadSessionResponse> {
  return post<RustupMultiVolumeUploadSessionResponse>(`/rustup-repositories/${repositoryCode}/import-multivolume-sessions`);
}

/** 查询多卷导入会话。 */
export function fetchRustupImportSession(
  repositoryCode: string,
  uploadId: string
): Promise<RustupMultiVolumeUploadSessionResponse> {
  return get<RustupMultiVolumeUploadSessionResponse>(
    `/rustup-repositories/${repositoryCode}/import-multivolume-sessions/${uploadId}`
  );
}

/** 上传单个卷文件。 */
export function uploadRustupImportVolume(
  repositoryCode: string,
  uploadId: string,
  volumeIndex: number,
  file: File
): Promise<RustupMultiVolumeUploadSessionResponse> {
  const form = new FormData();
  form.append('file', file);
  return upload<RustupMultiVolumeUploadSessionResponse>(
    `/rustup-repositories/${repositoryCode}/import-multivolume-sessions/${uploadId}/volumes/${volumeIndex}`,
    form
  );
}

/** 完成多卷导入。 */
export function completeRustupImportSession(
  repositoryCode: string,
  uploadId: string
): Promise<RustupSnapshotImportResponse[]> {
  return post<RustupSnapshotImportResponse[]>(
    `/rustup-repositories/${repositoryCode}/import-multivolume-sessions/${uploadId}/complete`
  );
}

/** 导出 Rustup 仓库包（GET，下载全部或仅已下载内容）。 */
export function exportRustupBundle(repositoryCode: string, downloadedOnly = true, fileName = 'rustup-repository.tar'): Promise<void> {
  return saveDownload({ url: `/rustup-repositories/${repositoryCode}/export`, params: { downloadedOnly }, fallbackName: fileName });
}

/** 按选择导出 Rustup 仓库包（POST，直接返回二进制）。 */
export function exportRustupBundleBySelection(
  repositoryCode: string,
  selection: RustupRepositoryExportSelection,
  fileName = 'rustup-repository.tar'
): Promise<void> {
  return saveDownload({ url: `/rustup-repositories/${repositoryCode}/export`, method: 'POST', data: selection, fallbackName: fileName });
}

/** 多卷导出查询参数：单卷上限与是否仅导出已下载文件走查询串，不进请求体。 */
export interface RustupMultiVolumeExportOptions {
  downloadedOnly?: boolean;
  maxVolumeSizeBytes?: number;
}

/** 生成多卷导出清单与卷文件。 */
export function createRustupMultiVolumeExport(
  repositoryCode: string,
  selection?: RustupRepositoryExportSelection,
  options?: RustupMultiVolumeExportOptions
): Promise<RustupRepositoryMultiVolumeExportResponse> {
  const params = options ? { ...options } : undefined;
  if (selection) {
    return post<RustupRepositoryMultiVolumeExportResponse>(
      `/rustup-repositories/${repositoryCode}/export-multivolume`,
      selection,
      { params }
    );
  }
  return get<RustupRepositoryMultiVolumeExportResponse>(
    `/rustup-repositories/${repositoryCode}/export-multivolume`,
    params
  );
}

/** 下载多卷导出产物文件。 */
export function downloadRustupExportFile(repositoryCode: string, fileName: string): Promise<void> {
  return saveDownload({ url: `/rustup-repositories/${repositoryCode}/exports/${fileName}`, fallbackName: fileName });
}

/** 导入 Rustup 仓库包（单文件）。 */
export function importRustupBundle(
  repositoryCode: string,
  file: File,
  selection?: RustupRepositoryImportSelection
): Promise<RustupSnapshotImportResponse[]> {
  const form = new FormData();
  form.append('file', file);
  if (selection) {
    form.append('selection', new Blob([JSON.stringify(selection)], { type: 'application/json' }));
  }
  return upload<RustupSnapshotImportResponse[]>(`/rustup-repositories/${repositoryCode}/import`, form);
}

/** 导入 Rustup 多卷仓库包。 */
export function importRustupMultiVolumeBundle(
  repositoryCode: string,
  manifest: File,
  volumes: File[],
  selection?: RustupRepositoryImportSelection
): Promise<RustupSnapshotImportResponse[]> {
  const form = new FormData();
  form.append('manifest', manifest);
  volumes.forEach((file) => form.append('volumes', file));
  if (selection) {
    form.append('selection', new Blob([JSON.stringify(selection)], { type: 'application/json' }));
  }
  return upload<RustupSnapshotImportResponse[]>(`/rustup-repositories/${repositoryCode}/import-multivolume`, form);
}
