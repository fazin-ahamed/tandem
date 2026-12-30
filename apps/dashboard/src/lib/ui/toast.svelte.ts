// SPDX-License-Identifier: AGPL-3.0-only
// One short confirmation at a time, announced politely. It can carry one thing to do about it, such as undoing it.
export type ToastAction = { label: string; run: () => void };
export const toasts = $state<{ message: string; action?: ToastAction }>({ message: '' });
let timer: ReturnType<typeof setTimeout> | undefined;

export function toast(message: string, action?: ToastAction) {
  toasts.message = message;
  toasts.action = action;
  clearTimeout(timer);
  timer = setTimeout(() => (toasts.message = ''), action ? 12_000 : 3500);
}
