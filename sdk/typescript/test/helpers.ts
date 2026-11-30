// SPDX-License-Identifier: AGPL-3.0-only
import type { FetchLike } from '../src/transport.js';

export interface Recorded {
  url: URL;
  method: string;
  headers: Headers;
  body: string | undefined;
  redirect: RequestInit['redirect'];
}

export type Reply = Response | ((recorded: Recorded) => Response | Promise<Response>);

/** A fetch stand-in that records each call and answers from a script, one reply per call (last one repeats). */
export function scriptedFetch(replies: Reply[]): { fetch: FetchLike; calls: Recorded[] } {
  const calls: Recorded[] = [];
  const fetch: FetchLike = async (url, init) => {
    const body = typeof init.body === 'string' ? init.body : init.body instanceof URLSearchParams ? init.body.toString() : undefined;
    const recorded: Recorded = {
      url,
      method: init.method ?? 'GET',
      headers: new Headers(init.headers),
      body,
      redirect: init.redirect,
    };
    calls.push(recorded);
    const reply = replies[Math.min(calls.length - 1, replies.length - 1)];
    if (reply === undefined) throw new Error('no scripted reply');
    return typeof reply === 'function' ? reply(recorded) : reply.clone();
  };
  return { fetch, calls };
}

export function json(status: number, body: unknown, headers: Record<string, string> = {}): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'content-type': 'application/json', ...headers },
  });
}

export function problem(status: number, code: string, detail: string, headers: Record<string, string> = {}): Response {
  return new Response(JSON.stringify({ type: 'about:blank', title: 'Error', status, code, detail }), {
    status,
    headers: { 'content-type': 'application/problem+json', ...headers },
  });
}

export const ORIGIN = 'https://tandem.test';
export const TOKEN = 'tnd_access_TESTONLY_0123456789';
