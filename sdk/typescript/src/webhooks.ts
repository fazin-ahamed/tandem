// SPDX-License-Identifier: AGPL-3.0-only
import { TandemError } from './errors.js';
import { constantTimeEquals } from './oauth.js';

/** Default freshness window, in seconds, either side of now. Matches what the server's clock skew allows. */
export const DEFAULT_TOLERANCE_SECONDS = 300;

interface Envelope<Type extends string, Data> {
  /** Unique per delivery. Retries of the same event keep it, so dedupe on it. */
  id: string;
  type: Type;
  /** RFC 3339 UTC, whole seconds. */
  created_at: string;
  data: Data;
}

export type ProjectTimeUpdated = Envelope<
  'project.time.updated',
  { grant_id: string; project_ids: string[]; policy_id: string; revision: string }
>;
export type ProjectMappingUpdated = Envelope<'project.mapping.updated', { grant_id: string; project_id: string }>;
export type MeasurementSuperseded = Envelope<
  'measurement.superseded',
  { grant_id: string; measurement_id: string; revision: string }
>;
export type GrantRevoked = Envelope<'grant.revoked', { grant_id: string }>;
export type Ping = Envelope<'ping', Record<string, never>>;
/** A type this SDK version does not know. Verified, but its data is unchecked. Ignore it or upgrade the SDK. */
export type UnknownWebhookEvent = Envelope<string, unknown>;

export type TandemWebhookEvent = ProjectTimeUpdated | ProjectMappingUpdated | MeasurementSuperseded | GrantRevoked | Ping | UnknownWebhookEvent;

export type HeaderSource =
  | Headers
  | Record<string, string | string[] | undefined>;

export interface VerifyOptions {
  /** Request headers. Names are matched case-insensitively. */
  headers: HeaderSource;
  /**
   * The body exactly as received, before any JSON parsing or re-serialization. A parsed object is refused, because
   * re-encoding it changes the bytes the signature covers.
   */
  body: string | Uint8Array;
  /** The `whsec_...` secret shown once when the webhook was created. */
  secret: string;
  toleranceSeconds?: number;
  /** Unix seconds. Tests use it. Defaults to the current time. */
  now?: number;
}

function header(source: HeaderSource, name: string): string | undefined {
  if (typeof Headers !== 'undefined' && source instanceof Headers) return source.get(name) ?? undefined;
  const wanted = name.toLowerCase();
  for (const [key, value] of Object.entries(source)) {
    if (key.toLowerCase() !== wanted) continue;
    // A repeated header is ambiguous, so treat it as absent rather than guess which copy to trust.
    return typeof value === 'string' ? value : undefined;
  }
  return undefined;
}

function invalid(code: TandemError['code'], message: string): TandemError {
  return new TandemError({ code, message });
}

/**
 * Verifies a Tandem webhook the way crates/server/src/webhooks.rs signs it:
 * `Tandem-Signature: v1=` + hex(HMAC-SHA256(secret, `${Tandem-Timestamp}.${rawBody}`)), with the secret as UTF-8.
 * Checks the timestamp window, compares signatures in constant time, and returns the typed event.
 * It does not remember delivery IDs. Receivers must dedupe on `id`, since a replay inside the window passes.
 */
export async function verify(options: VerifyOptions): Promise<TandemWebhookEvent> {
  const { headers, body, secret } = options;
  const deliveryId = header(headers, 'tandem-delivery');
  const timestamp = header(headers, 'tandem-timestamp');
  const signature = header(headers, 'tandem-signature');
  if (deliveryId === undefined || timestamp === undefined || signature === undefined) {
    throw invalid('signature_missing', 'Missing Tandem-Delivery, Tandem-Timestamp or Tandem-Signature.');
  }
  if (typeof body !== 'string' && !(body instanceof Uint8Array)) {
    throw invalid('raw_body_required', 'Pass the raw request body (string or bytes), not a parsed object.');
  }
  if (!/^\d{1,12}$/.test(timestamp)) throw invalid('signature_invalid', 'Tandem-Timestamp is not a Unix time.');

  const now = options.now ?? Math.floor(Date.now() / 1000);
  const tolerance = options.toleranceSeconds ?? DEFAULT_TOLERANCE_SECONDS;
  if (Math.abs(now - Number(timestamp)) > tolerance) {
    throw invalid('timestamp_out_of_window', 'The webhook timestamp is outside the replay window.');
  }

  const bodyBytes = typeof body === 'string' ? new TextEncoder().encode(body) : body;
  const prefix = new TextEncoder().encode(`${timestamp}.`);
  const message = new Uint8Array(prefix.length + bodyBytes.length);
  message.set(prefix, 0);
  message.set(bodyBytes, prefix.length);

  const key = await globalThis.crypto.subtle.importKey(
    'raw',
    new TextEncoder().encode(secret),
    { name: 'HMAC', hash: 'SHA-256' },
    false,
    ['sign'],
  );
  const mac = new Uint8Array(await globalThis.crypto.subtle.sign('HMAC', key, message));
  const expected = Array.from(mac, (byte) => byte.toString(16).padStart(2, '0')).join('');

  // Every candidate is compared, so timing does not reveal which one matched.
  const candidates = signature.split(/[\s,]+/).filter((part) => part.startsWith('v1=')).map((part) => part.slice(3));
  let matched = false;
  for (const candidate of candidates) matched = constantTimeEquals(candidate, expected) || matched;
  if (!matched) throw invalid('signature_invalid', 'The webhook signature does not match.');

  const text = typeof body === 'string' ? body : new TextDecoder('utf-8', { fatal: true }).decode(body);
  let event: Partial<TandemWebhookEvent>;
  try {
    event = JSON.parse(text) as Partial<TandemWebhookEvent>;
  } catch (cause) {
    throw new TandemError({ code: 'invalid_event', message: 'The signed body is not JSON.', cause });
  }
  if (typeof event.id !== 'string' || typeof event.type !== 'string' || typeof event.created_at !== 'string' || typeof event.data !== 'object' || event.data === null) {
    throw invalid('invalid_event', 'The signed body is not a Tandem event.');
  }
  if (event.id !== deliveryId) throw invalid('delivery_mismatch', 'Tandem-Delivery does not match the event id.');
  return event as TandemWebhookEvent;
}

/** The webhook helpers, for code that verifies deliveries without a client. */
export const webhooks = { verify };
