import { beforeEach, describe, expect, it } from 'vitest';
import {
  UPLOAD_RESUME_TTL_MS,
  cargoUploadResumeScope,
  clearUploadResume,
  loadUploadResume,
  rustupUploadResumeScope,
  saveUploadResume
} from './uploadResume';

describe('uploadResume', () => {
  beforeEach(() => {
    localStorage.clear();
  });

  it('scopes cargo and rustup records independently', () => {
    expect(cargoUploadResumeScope('core')).toBe('cargo-bundle:core');
    expect(rustupUploadResumeScope('main')).toBe('rustup-multivolume:main');
  });

  it('saves, loads and clears a resume record', () => {
    const cargoScope = cargoUploadResumeScope('core');
    const rustupScope = rustupUploadResumeScope('core');
    saveUploadResume(cargoScope, { uploadId: 'upload-1', fileName: 'demo.crate', totalSize: 4096 });
    saveUploadResume(rustupScope, { uploadId: 'upload-2' });

    const cargo = loadUploadResume(cargoScope);
    expect(cargo).not.toBeNull();
    expect(cargo?.uploadId).toBe('upload-1');
    expect(cargo?.fileName).toBe('demo.crate');
    expect(cargo?.totalSize).toBe(4096);
    expect(cargo!.expiresAt - cargo!.savedAt).toBe(UPLOAD_RESUME_TTL_MS);
    expect(loadUploadResume(rustupScope)?.uploadId).toBe('upload-2');

    clearUploadResume(cargoScope);
    expect(loadUploadResume(cargoScope)).toBeNull();
    expect(loadUploadResume(rustupScope)?.uploadId).toBe('upload-2');
  });

  it('drops expired and corrupted records', () => {
    const scope = cargoUploadResumeScope('expired');
    const key = 'cratestack-upload-resume:' + scope;
    localStorage.setItem(key, JSON.stringify({ uploadId: 'old', savedAt: 1, expiresAt: 2 }));
    expect(loadUploadResume(scope)).toBeNull();
    expect(localStorage.getItem(key)).toBeNull();

    localStorage.setItem(key, '{not-json');
    expect(loadUploadResume(scope)).toBeNull();
    expect(localStorage.getItem(key)).toBeNull();

    localStorage.setItem(key, JSON.stringify({ uploadId: '', expiresAt: Date.now() + 1000 }));
    expect(loadUploadResume(scope)).toBeNull();
  });
});
