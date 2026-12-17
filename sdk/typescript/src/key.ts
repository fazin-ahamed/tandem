// SPDX-License-Identifier: AGPL-3.0-only
import { TandemError } from './errors.js';
import { type FetchLike, type TransportOptions, Transport } from './transport.js';
import type { CallOptions } from './types.js';

export interface TandemKeyOptions extends Omit<TransportOptions, 'fetch'> {
  /** The key from Setup, "Use an editor plugin instead". Treat it like a password. */
  apiKey: string;
  fetch?: FetchLike;
}

/** A calendar day, `2026-11-01`. Whole UTC days, the last one counted, as WakaTime and Hackatime read them. */
export type Day = string;

export interface Today {
  /** Counted time so far today (UTC), the same figure the editor status bar shows. */
  seconds: number;
  text: string;
}

export interface DaySummary {
  /** Midnight UTC of the day. */
  time: string;
  projects: { id: string; name: string; total_seconds: number; percent: number }[];
}

export interface SendHeartbeat {
  /** Unix seconds. */
  time: number;
  project?: string;
  language?: string;
  category?: string;
  is_write?: boolean;
}

const DAY = /^\d{4}-\d{2}-\d{2}$/;
const KEY = /^(waka_)?[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const BASE = '/api/compat/wakatime/v1/users/current';

function day(value: Day, name: string): Day {
  if (!DAY.test(value)) throw new TandemError({ code: 'invalid_argument', message: `${name} must be a day such as 2026-11-01.` });
  return value;
}

/**
 * The simple way in, like Hackatime: one API key, no sign-in flow. It sends heartbeats and reads your own counted
 * time. Apps that read other people's hours use `Tandem` with the OAuth flow instead, because a key is yours alone.
 *
 * ```ts
 * const tandem = new TandemKey({ baseUrl: 'https://app.tandem.fazin.surf', apiKey });
 * const { seconds, text } = await tandem.today();
 * ```
 */
export class TandemKey {
  readonly #transport: Transport;

  constructor(options: TandemKeyOptions) {
    if (!KEY.test(options.apiKey.trim())) {
      throw new TandemError({ code: 'invalid_argument', message: 'apiKey must be the UUID shown in Setup.' });
    }
    const { apiKey, ...rest } = options;
    const key = apiKey.trim();
    this.#transport = new Transport(rest, () => key);
  }

  /** Counted time so far today. This is Tandem's published figure, never a sum of heartbeats. */
  async today(call?: CallOptions): Promise<Today> {
    const body = (await this.#transport.send({ method: 'GET', path: `${BASE}/statusbar/today`, retryable: true }, call)) as {
      data: { grand_total: { total_seconds: number; text: string } };
    };
    return { seconds: body.data.grand_total.total_seconds, text: body.data.grand_total.text };
  }

  /** Counted time by day and project. Both days are included. */
  async summaries(range: { from: Day; to: Day; project?: string }, call?: CallOptions): Promise<{ data: DaySummary[]; total_seconds: number }> {
    const query: Record<string, string> = { from: day(range.from, 'from'), to: day(range.to, 'to') };
    if (range.project) query['project'] = range.project;
    return (await this.#transport.send({ method: 'GET', path: `${BASE}/summaries`, query, retryable: true }, call)) as {
      data: DaySummary[];
      total_seconds: number;
    };
  }

  /** Sends heartbeats the way a WakaTime plugin does, so a script or a harness can report work with no recorder. */
  async heartbeats(beats: SendHeartbeat[], call?: CallOptions): Promise<void> {
    if (beats.length === 0 || beats.length > 200) {
      throw new TandemError({ code: 'invalid_argument', message: 'Send between 1 and 200 heartbeats at a time.' });
    }
    await this.#transport.send({ method: 'POST', path: `${BASE}/heartbeats.bulk`, json: beats, retryable: false, expect: 'none' }, call);
  }
}
