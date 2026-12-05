import { get } from './http';
import { saveDownload } from './download';
import type { ArtifactResponse, PageResult } from './types';

/** 制品查询条件。 */
export interface ArtifactQuery {
  keyword?: string;
  kind?: number;
  page?: number;
  size?: number;
}

/** 分页查询制品。 */
export function fetchArtifacts(query: ArtifactQuery): Promise<PageResult<ArtifactResponse>> {
  return get<PageResult<ArtifactResponse>>('/artifacts', { ...query });
}

/** 下载制品。 */
export function downloadArtifact(artifactId: number, fileName: string): Promise<void> {
  return saveDownload({ url: `/artifacts/${artifactId}/download`, fallbackName: fileName });
}
