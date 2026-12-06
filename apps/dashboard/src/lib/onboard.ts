// SPDX-License-Identifier: AGPL-3.0-only
// The way in: sign up, install and approve. The order differs for someone who installed first.

export type Stage = 'Sign up' | 'Install' | 'Approve';
export type Step = { title: Stage; text: string; state: 'done' | 'now' | 'next' };

const text: Record<Stage, string> = {
  'Sign up': 'One click with Hack Club. No password, no invite code.',
  Install: 'One command on Linux, macOS or Windows.',
  Approve: 'Say yes to your computer in the browser.',
};

export const signUpFirst: Stage[] = ['Sign up', 'Install', 'Approve'];
export const installFirst: Stage[] = ['Install', 'Sign up', 'Approve'];

/** The steps in `order`, with `now` the index of the current one. An index past the end marks them all done. */
export function route(order: Stage[], now: number): Step[] {
  return order.map((title, i) => ({ title, text: text[title], state: i < now ? 'done' : i === now ? 'now' : 'next' }));
}
