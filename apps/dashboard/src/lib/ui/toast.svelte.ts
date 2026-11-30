// SPDX-License-Identifier: AGPL-3.0-only
// One short confirmation at a time, announced politely.
export const toasts = $state({ message: '' });
let timer: ReturnType<typeof setTimeout> | undefined;

export function toast(message: string) {
  toasts.message = message;
  clearTimeout(timer);
  timer = setTimeout(() => (toasts.message = ''), 3500);
}
