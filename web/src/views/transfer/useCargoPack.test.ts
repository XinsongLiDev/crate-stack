import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createCargoTransferState } from './cargoTransferState';
import { useCargoPack } from './useCargoPack';
import { createCargoBundlePackTask, packCargoBundle } from '@/api/cargo';

vi.mock('@/api/cargo', () => ({
  createCargoBundlePackTask: vi.fn(),
  downloadCargoBundlePackTask: vi.fn(),
  fetchCargoBundlePackTask: vi.fn(),
  packCargoBundle: vi.fn()
}));
vi.mock('@/api/http', () => ({
  formatProblem: (error: unknown, fallback: string) => {
    const problem = error as { code?: string; message?: string; requestId?: string };
    return `${fallback} [${problem.code}: ${problem.message} @${problem.requestId}]`;
  }
}));
vi.mock('element-plus', () => ({
  ElMessage: { success: vi.fn(), warning: vi.fn(), error: vi.fn(), info: vi.fn() }
}));

const t = ((key: string) => key) as unknown as Parameters<typeof createCargoTransferState>[0];
const mockedCreateTask = vi.mocked(createCargoBundlePackTask);
const mockedPack = vi.mocked(packCargoBundle);

describe('useCargoPack error reporting', () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it('shows problem detail and releases the loading flag when task creation fails', async () => {
    mockedCreateTask.mockRejectedValueOnce({ code: '40008', message: 'bad bundle', requestId: 'req-1' });
    const state = createCargoTransferState(t);
    state.registryCode.value = 'main';
    const pack = useCargoPack(t, state);

    await pack.packInBackground();

    expect(state.formError.value).toBe('transfer.cargo.msg.packTaskCreateFailed [40008: bad bundle @req-1]');
    expect(state.packingTask.value).toBe(false);
  });

  it('shows problem detail and clears the loading flag when local packing fails', async () => {
    mockedPack.mockRejectedValueOnce({ code: '40901', message: 'duplicate', requestId: 'req-2' });
    const state = createCargoTransferState(t);
    state.registryCode.value = 'main';
    const pack = useCargoPack(t, state);

    await pack.pack();

    expect(state.formError.value).toBe('transfer.cargo.msg.packFailed [40901: duplicate @req-2]');
    expect(state.packing.value).toBe(false);
  });
});
