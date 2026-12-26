import { browser } from 'wxt/browser';
import { NATIVE_HOST, STATUS_REQUEST, type ActivityRequest } from './contract';

export const NATIVE_TIMEOUT_MS = 4_000;

/**
 * One request, one reply. Resolves undefined when the host is missing, the call fails or times out.
 * A late reply after the timeout is ignored: nothing is retried or queued.
 */
export async function exchange(request: ActivityRequest | typeof STATUS_REQUEST | import('./recovery').Request): Promise<unknown> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<undefined>((resolve) => {
    timer = setTimeout(() => resolve(undefined), NATIVE_TIMEOUT_MS);
  });
  try {
    return await Promise.race([browser.runtime.sendNativeMessage(NATIVE_HOST, request), timeout]);
  } catch {
    return undefined;
  } finally {
    clearTimeout(timer);
  }
}
