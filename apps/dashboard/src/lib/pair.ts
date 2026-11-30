// SPDX-License-Identifier: AGPL-3.0-only
// Browser pairing: the request a computer makes when it signs in from the terminal. It's checked before anything is
// shown or sent. A code only ever goes back to this computer's loopback address, on the port the request named.

export interface Pairing {
  port: number;
  state: string;
  challenge: string;
  platform: string;
}

/** The request in the page's address, or null when any part is missing or malformed. */
export function parsePairing(params: { get(name: string): string | null }): Pairing | null {
  const port = params.get('port') ?? '';
  const state = params.get('state') ?? '';
  const challenge = params.get('challenge') ?? '';
  const platform = params.get('platform') ?? '';
  const number = /^[1-9][0-9]{0,4}$/.test(port) ? Number(port) : NaN;
  if (!Number.isInteger(number) || number < 1024 || number > 65535) return null;
  if (!/^[A-Za-z0-9_-]{20,128}$/.test(state)) return null;
  if (!/^[A-Za-z0-9_-]{43}$/.test(challenge)) return null;
  if (!/^[a-z0-9_-]{1,40}$/.test(platform)) return null;
  return { port: number, state, challenge, platform };
}

function callback(pairing: Pairing, answer: Record<string, string>): string {
  // The address is built from the validated port alone: no other host, path or scheme is possible.
  const query = new URLSearchParams({ ...answer, state: pairing.state });
  return `http://127.0.0.1:${pairing.port}/callback?${query}`;
}

/** Where the browser goes once the member approves: the code, and the state the computer started with. */
export const approvedUrl = (pairing: Pairing, code: string): string => callback(pairing, { code });

/** Where the browser goes when the member denies. */
export const deniedUrl = (pairing: Pairing): string => callback(pairing, { error: 'denied' });

const systems: Record<string, string> = { linux: 'Linux', macos: 'Mac', windows: 'Windows' };

/** A name for the device that says nothing personal: never the hostname or a user name. */
export function defaultDeviceName(platform: string): string {
  const system = systems[platform.split('-')[0]];
  return system ? `${system} computer` : 'This computer';
}
