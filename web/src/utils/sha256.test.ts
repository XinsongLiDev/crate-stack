import { createHash } from 'node:crypto';
import { describe, expect, it } from 'vitest';
import { Sha256 } from './sha256';

function digest(data: Uint8Array): string {
  return new Sha256().update(data).digestHex();
}

describe('Sha256', () => {
  it('matches standard SHA-256 vectors', () => {
    const encoder = new TextEncoder();
    expect(digest(new Uint8Array())).toBe('e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855');
    expect(digest(encoder.encode('abc'))).toBe('ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad');
    expect(digest(encoder.encode('a'.repeat(1_000_000)))).toBe(
      'cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0'
    );
  });

  it('matches Node crypto across block boundaries and chunked updates', () => {
    const bytes = new Uint8Array(200_003);
    for (let index = 0; index < bytes.length; index += 1) {
      bytes[index] = (index * 31 + 7) & 0xff;
    }
    const hasher = new Sha256();
    const chunkSizes = [0, 1, 55, 56, 63, 64, 65, 1024, 4097, 13_371];
    let offset = 0;
    let chunkIndex = 0;
    while (offset < bytes.length) {
      const size = chunkSizes[chunkIndex % chunkSizes.length];
      chunkIndex += 1;
      if (size === 0) {
        continue;
      }
      hasher.update(bytes.subarray(offset, Math.min(offset + size, bytes.length)));
      offset += size;
    }
    expect(hasher.digestHex()).toBe(createHash('sha256').update(bytes).digest('hex'));
  });
});
