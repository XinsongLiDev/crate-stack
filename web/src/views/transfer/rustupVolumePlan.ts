/**
 * rustup 多卷上传的卷选择与计划计算。
 *
 * 与服务端清单中的 `volumeIndex` 对齐：中断续传或只选择部分卷时，
 * 不能按用户选择顺序重新编号，必须使用清单中的原始卷序号。
 */
import type { RustupMultiVolumeManifest } from '@/api/types';

/** 卷选择校验失败的原因，由调用方翻译成用户文案。 */
export type RustupVolumePlanError =
  | { kind: 'notInManifest'; fileName: string }
  | { kind: 'sizeMismatch'; fileName: string; expectedSize: number; actualSize: number };

/** 待上传的单卷及其清单卷序号。 */
export interface RustupVolumeUploadItem {
  file: File;
  volumeIndex: number;
}

/** 卷上传计划结果。 */
export type RustupVolumePlanResult =
  | { ok: true; plan: RustupVolumeUploadItem[] }
  | { ok: false; error: RustupVolumePlanError };

/** 按清单顺序排列用户选择的卷文件，清单外的文件排在末尾。 */
export function orderVolumeFilesByManifest(
  files: File[],
  manifest: RustupMultiVolumeManifest | null
): File[] {
  const order = manifest?.volumes ?? [];
  if (!order.length) {
    return files;
  }
  const rank = new Map<string, number>(order.map((volume) => [volume.fileName, volume.volumeIndex]));
  return [...files].sort((left, right) => {
    const leftRank = rank.get(left.name) ?? Number.MAX_SAFE_INTEGER;
    const rightRank = rank.get(right.name) ?? Number.MAX_SAFE_INTEGER;
    return leftRank - rightRank;
  });
}

/** 根据清单与已上传卷计算本次需要上传的卷，跳过已上传与重复选择的卷。 */
export function planRustupVolumeUpload(
  manifest: RustupMultiVolumeManifest | null,
  files: File[],
  uploadedVolumes: number[]
): RustupVolumePlanResult {
  if (!manifest || !manifest.volumes.length) {
    return { ok: false, error: { kind: 'notInManifest', fileName: '' } };
  }
  const manifestByName = new Map(manifest.volumes.map((volume) => [volume.fileName, volume]));
  const alreadyUploaded = new Set(uploadedVolumes);
  const planned = new Set<number>();
  const plan: RustupVolumeUploadItem[] = [];
  for (const file of files) {
    const metadata = manifestByName.get(file.name);
    if (!metadata) {
      return { ok: false, error: { kind: 'notInManifest', fileName: file.name } };
    }
    if (metadata.sizeBytes !== file.size) {
      return {
        ok: false,
        error: {
          kind: 'sizeMismatch',
          fileName: file.name,
          expectedSize: metadata.sizeBytes,
          actualSize: file.size
        }
      };
    }
    if (alreadyUploaded.has(metadata.volumeIndex) || planned.has(metadata.volumeIndex)) {
      continue;
    }
    planned.add(metadata.volumeIndex);
    plan.push({ file, volumeIndex: metadata.volumeIndex });
  }
  plan.sort((left, right) => left.volumeIndex - right.volumeIndex);
  return { ok: true, plan };
}
