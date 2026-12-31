import { describe, expect, it } from 'vitest';
import type { RustupMultiVolumeManifest } from '@/api/types';
import { orderVolumeFilesByManifest, planRustupVolumeUpload } from './rustupVolumePlan';

function volume(index: number, sizeBytes = 3) {
  return {
    volumeIndex: index,
    fileName: `rustup-${index}.tar`,
    sizeBytes,
    sha256: 'a'.repeat(64)
  };
}

function manifest(count = 3): RustupMultiVolumeManifest {
  const volumes = Array.from({ length: count }, (_, index) => volume(index));
  return {
    format: 'cratestack-rustup-repository',
    version: 2,
    totalVolumes: count,
    maxVolumeSizeBytes: 1024,
    volumes
  };
}

function file(name: string, content = 'abc'): File {
  return new File([content], name, { type: 'application/octet-stream' });
}

describe('orderVolumeFilesByManifest', () => {
  it('orders files by manifest volume index regardless of selection order', () => {
    const ordered = orderVolumeFilesByManifest(
      [file('rustup-2.tar'), file('unknown.tar'), file('rustup-0.tar')],
      manifest()
    );
    expect(ordered.map((item) => item.name)).toEqual(['rustup-0.tar', 'rustup-2.tar', 'unknown.tar']);
  });
});

describe('planRustupVolumeUpload', () => {
  it('keeps manifest volume indexes when only later volumes are selected after a resume', () => {
    const result = planRustupVolumeUpload(manifest(), [file('rustup-2.tar'), file('rustup-1.tar')], [0]);
    expect('plan' in result).toBe(true);
    if (!('plan' in result)) {
      return;
    }
    expect(result.plan.map((item) => item.volumeIndex)).toEqual([1, 2]);
  });

  it('skips uploaded and duplicate volume selections', () => {
    const result = planRustupVolumeUpload(
      manifest(),
      [file('rustup-0.tar'), file('rustup-0.tar'), file('rustup-1.tar')],
      [0]
    );
    expect('plan' in result).toBe(true);
    if (!('plan' in result)) {
      return;
    }
    expect(result.plan.map((item) => item.volumeIndex)).toEqual([1]);
  });

  it('reports files missing from the manifest', () => {
    const result = planRustupVolumeUpload(manifest(), [file('other.tar')], []);
    expect(result).toEqual({ ok: false, error: { kind: 'notInManifest', fileName: 'other.tar' } });
  });

  it('reports size mismatches with expected and actual sizes', () => {
    const result = planRustupVolumeUpload(manifest(), [file('rustup-0.tar', 'toolong')], []);
    expect(result).toEqual({
      ok: false,
      error: { kind: 'sizeMismatch', fileName: 'rustup-0.tar', expectedSize: 3, actualSize: 7 }
    });
  });
});
