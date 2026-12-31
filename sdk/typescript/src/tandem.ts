// SPDX-License-Identifier: AGPL-3.0-only
import { TandemError } from './errors.js';
import { compareAuthorizedMeasurements, overlapAuthorizedMeasurements, type Allocations, type CreditOverlap, type MeasurementPin, type MeasurementComparison } from './compare.js';
import { decideAuthorizedClaims, MAX_CLAIMS, type FullClaimPin, type JointDecision } from './joint.js';
import { makeReviewSummary, type ReviewPin, type ReviewSummary } from './review.js';
import { OAuth } from './oauth.js';
import { type FetchLike, type TransportOptions, Transport } from './transport.js';
import { webhooks } from './webhooks.js';
import type {
  Analytics,
  CallOptions,
  Days,
  Evidence,
  EvidenceRequest,
  Measurement,
  Me,
  Project,
  TimeResult,
  Window,
} from './types.js';

export interface TandemOptions extends Omit<TransportOptions, 'fetch'> {
  /** The user's access token from the OAuth flow. Not needed for oauth.* calls. */
  accessToken?: string;
  /** Replace fetch, for tests or a custom agent. It receives the same redirect and timeout rules. */
  fetch?: FetchLike;
}

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const RFC3339 = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:\d{2})$/i;
const MAX_WINDOW_MS = 400 * 86_400_000;

function assertUuid(value: string, name: string): string {
  if (!UUID.test(value)) throw new TandemError({ code: 'invalid_argument', message: `${name} must be a UUID.` });
  return value;
}

/** Returns the RFC 3339 form the server expects, or throws. Date-only strings are refused, not guessed. */
function rfc3339(value: Date | string, name: string): string {
  if (value instanceof Date) {
    if (Number.isNaN(value.getTime())) throw new TandemError({ code: 'invalid_argument', message: `${name} is not a valid date.` });
    return value.toISOString();
  }
  if (!RFC3339.test(value) || Number.isNaN(Date.parse(value))) {
    throw new TandemError({ code: 'invalid_argument', message: `${name} must be RFC 3339 with a time and offset, such as 2026-11-01T00:00:00Z.` });
  }
  return value;
}

/** Checks the window the way the server does (to after from, at most 400 days) so mistakes fail before a request. */
function windowQuery(window: Window): Record<string, string> {
  const from = rfc3339(window.from, 'from');
  const to = rfc3339(window.to, 'to');
  const span = Date.parse(to) - Date.parse(from);
  if (span <= 0 || span > MAX_WINDOW_MS) {
    throw new TandemError({ code: 'invalid_argument', message: '`to` must be after `from`, at most 400 days later.' });
  }
  return { from, to };
}

export interface MeasurementInput {
  projectId: string;
  from: Date | string;
  to: Date | string;
  /** Refuses to pin with a 409 `revision_changed` if the figure moved since you read it. */
  expectedRevision?: string;
  /**
   * Makes the create idempotent for this grant (1 to 200 characters). Omit it and the SDK sends a fresh random key,
   * which protects retries inside one call only. Pass your own to survive a crash and retry the same request.
   */
  idempotencyKey?: string;
}

/** What a program asks for. Only `evidence:read` is needed, and the owner approves the `extra` items. */
export interface EvidenceRequestInput {
  /** Your own key, 1 to 200 characters. Sending it again for the same app and pin returns the first request. */
  requestKey: string;
  purpose: 'verification' | 'dispute' | 'audit';
  /** What you want beyond the pinned figure and the representative sample. Each one waits for the owner. */
  extra?: ('intervals' | 'devices' | 'findings')[];
  /** The exact half-open window returned by an inspect decision. A dispute can request intervals alone. */
  intervalWindow?: { startMs: number; endMs: number };
  /** Ask only whether supported direct credit reaches a fixed threshold. Requires verification and no extra fields. */
  requiredDirectMs?: number;
}

/**
 * Entry point. Every method maps to one server route in apps/dashboard/openapi.json. Responses keep the server's
 * snake_case field names. Only `total_seconds` (`number | null`) needs a null check.
 */
export class Tandem {
  readonly oauth: OAuth;
  readonly webhooks = webhooks;
  readonly me: { get(call?: CallOptions): Promise<Me> };
  readonly projects: {
    list(call?: CallOptions): Promise<Project[]>;
    get(id: string, call?: CallOptions): Promise<Project>;
    time(id: string, window: Window, call?: CallOptions): Promise<TimeResult>;
    days(id: string, window: Window, call?: CallOptions): Promise<Days>;
    analytics(id: string, window: Window, call?: CallOptions): Promise<Analytics>;
  };
  readonly time: { get(window: Window, call?: CallOptions): Promise<TimeResult> };
  readonly days: { get(window: Window, call?: CallOptions): Promise<Days> };
  readonly measurements: {
    create(input: MeasurementInput, call?: CallOptions): Promise<Measurement>;
    get(id: string, call?: CallOptions): Promise<Measurement>;
    /** Two independent, freshly authorized pin reads; no evidence extras, raw rows or credit decisions. */
    overlap(before: MeasurementPin, after: MeasurementPin, call?: CallOptions & {allocated?: Allocations}): Promise<CreditOverlap>;
    /** Determine whether enough credit lies outside the union of full prior allocations. Never reserves time. */
    joint(prior: readonly FullClaimPin[], proposal: FullClaimPin, requiredMs: number, call?: CallOptions): Promise<JointDecision>;
    compare(before: MeasurementPin, after: MeasurementPin, call?: CallOptions): Promise<MeasurementComparison>;
  };
  readonly evidence: {
    summary(
      target: { measurementId: string } | { projectId: string; from: Date | string; to: Date | string },
      call?: CallOptions,
    ): Promise<Evidence>;
    /** The owner's side (their list and their answer) is session-only and has no SDK method. */
    readonly requests: {
      create(
        measurementId: string,
        input: EvidenceRequestInput,
        call?: CallOptions,
      ): Promise<EvidenceRequest>;
      get(id: string, call?: CallOptions): Promise<EvidenceRequest>;
      /** Reads the exact authorized request afresh; exposes a small, non-adjudicating review view. */
      review(pin: ReviewPin, call?: CallOptions): Promise<ReviewSummary>;
      /** Read one approved fixed answer. An unavailable or declined answer implies no finding. */
      answer(pin: ReviewPin, requiredDirectMs: number, call?: CallOptions): Promise<'established' | 'unresolved'>;
    };
  };

  readonly #transport: Transport;
  #accessToken: string | undefined;
  #grantEpoch = 0;

  constructor(options: TandemOptions) {
    this.#accessToken = options.accessToken;
    const { accessToken: _ignored, ...transportOptions } = options;
    this.#transport = new Transport(transportOptions, () => this.#accessToken, () => this.#grantEpoch);
    this.oauth = new OAuth(this.#transport);

    // GETs are safe to retry. Each route's response type is checked against the OpenAPI document by the caller's types.
    const get = <T>(path: string, query?: Record<string, string>, call?: CallOptions): Promise<T> =>
      this.#transport.send({ method: 'GET', path, ...(query ? { query } : {}), retryable: true }, call) as Promise<T>;

    this.me = { get: async (call) => get<Me>('/api/v1/me', undefined, call) };
    this.projects = {
      list: async (call) => get<Project[]>('/api/v1/projects', undefined, call),
      get: async (id, call) => get<Project>(`/api/v1/projects/${assertUuid(id, 'project id')}`, undefined, call),
      time: async (id, window, call) => get<TimeResult>(`/api/v1/projects/${assertUuid(id, 'project id')}/time`, windowQuery(window), call),
      days: async (id, window, call) => get<Days>(`/api/v1/projects/${assertUuid(id, 'project id')}/days`, windowQuery(window), call),
      analytics: async (id, window, call) => get<Analytics>(`/api/v1/projects/${assertUuid(id, 'project id')}/analytics`, windowQuery(window), call),
    };
    this.time = { get: async (window, call) => get<TimeResult>('/api/v1/time', windowQuery(window), call) };
    this.days = { get: async (window, call) => get<Days>('/api/v1/days', windowQuery(window), call) };
    const authorized = async (pins: readonly MeasurementPin[], call?: CallOptions) => {
        const copyPin = (p: MeasurementPin): MeasurementPin => {
          const {measurementId, projectId, revision} = p ?? {};
          if (typeof measurementId !== 'string' || typeof projectId !== 'string' ||
              typeof revision !== 'string' || !revision.trim()) {
            throw new TandemError({code: 'invalid_argument', message: 'A measurement ID, project ID, and expected revision are required.'});
          }
          return {measurementId: assertUuid(measurementId, 'measurement id'), projectId: assertUuid(projectId, 'project id'), revision};
        };
        const frozen = pins.map(copyPin);
        const epoch = this.#grantEpoch;
        const assertSameGrant = () => {
          if (epoch !== this.#grantEpoch) {
            throw new TandemError({code: 'authorization_changed', message: 'The access token changed. Start a new comparison.'});
          }
        };
        const read = (pin: MeasurementPin) => this.#transport.send({
          method: 'GET', path: `/api/v1/measurements/${pin.measurementId}`, retryable: true, assertSameGrant,
        }, call) as Promise<Measurement>;
        const rows = await Promise.all(frozen.map(read));
        assertSameGrant();
        return {frozen, rows};
    };
    const authorizedPair = async (before: MeasurementPin, after: MeasurementPin, call?: CallOptions) => {
        const {frozen, rows} = await authorized([before, after], call);
        return [frozen[0]!, rows[0]!, frozen[1]!, rows[1]!] as const;
    };
    this.measurements = {
      create: async (input, call) => {
        const body: Record<string, unknown> = {
          project_id: assertUuid(input.projectId, 'projectId'),
          from: rfc3339(input.from, 'from'),
          to: rfc3339(input.to, 'to'),
        };
        if (input.expectedRevision !== undefined) body['expected_revision'] = input.expectedRevision;
        const key = input.idempotencyKey ?? globalThis.crypto.randomUUID();
        if (key.length < 1 || key.length > 200) {
          throw new TandemError({ code: 'invalid_argument', message: 'idempotencyKey is 1 to 200 characters.' });
        }
        // Retried only because the key makes a replay return the same measurement instead of a second one.
        return this.#transport.send(
          { method: 'POST', path: '/api/v1/measurements', json: body, idempotencyKey: key, retryable: true },
          call,
        ) as Promise<Measurement>;
      },
      get: async (id, call) => get<Measurement>(`/api/v1/measurements/${assertUuid(id, 'measurement id')}`, undefined, call),
      compare: async (before, after, call) => compareAuthorizedMeasurements(...await authorizedPair(before, after, call)),
      joint: async (prior, proposal, requiredMs, call) => {
        if (!Array.isArray(prior) || prior.length >= MAX_CLAIMS ||
            !Number.isSafeInteger(requiredMs) || requiredMs < 1) return 'unresolved';
        const pins: FullClaimPin[] = [...prior, proposal].map(p => ({
          measurementId: p?.measurementId, projectId: p?.projectId, revision: p?.revision, allocatedMs: p?.allocatedMs,
        }));
        if (pins.some(p => !Number.isSafeInteger(p.allocatedMs) || p.allocatedMs < 0)) return 'unresolved';
        const {rows} = await authorized(pins, call);
        return decideAuthorizedClaims(pins, rows, requiredMs);
      },
      overlap: async (before, after, call) => {
        const allocation = call?.allocated;
        const frozen = allocation === undefined ? undefined : {beforeMs: allocation?.beforeMs, afterMs: allocation?.afterMs};
        return overlapAuthorizedMeasurements(...await authorizedPair(before, after, call), frozen);
      },
    };
    this.evidence = {
      summary: async (target, call) => {
        if ('measurementId' in target) {
          return get<Evidence>(`/api/v1/measurements/${assertUuid(target.measurementId, 'measurement id')}/evidence`, undefined, call);
        }
        return get<Evidence>(
          `/api/v1/projects/${assertUuid(target.projectId, 'project id')}/evidence`,
          windowQuery({ from: target.from, to: target.to }),
          call,
        );
      },
      requests: {
        create: async (measurementId, input, call) => {
          const key = input.requestKey;
          if (key.length < 1 || key.length > 200) {
            throw new TandemError({ code: 'invalid_argument', message: 'requestKey is 1 to 200 characters.' });
          }
          const body: Record<string, unknown> = { request_key: key, purpose: input.purpose };
          if (input.extra !== undefined) body['extra'] = input.extra;
          if (input.requiredDirectMs !== undefined) {
            if (!Number.isSafeInteger(input.requiredDirectMs) || input.requiredDirectMs <= 0 ||
                input.purpose !== 'verification' || input.intervalWindow !== undefined || input.extra?.length) {
              throw new TandemError({ code: 'invalid_argument', message: 'A fixed requirement needs positive whole milliseconds and verification alone.' });
            }
            body['required_direct_ms'] = input.requiredDirectMs;
            body['extra'] = ['answer'];
          }
          if (input.intervalWindow !== undefined) {
            const { startMs, endMs } = input.intervalWindow;
            if (input.purpose !== 'dispute' || input.extra?.length !== 1 || input.extra[0] !== 'intervals' ||
                !Number.isSafeInteger(startMs) || !Number.isSafeInteger(endMs) || startMs >= endMs) {
              throw new TandemError({ code: 'invalid_argument', message: 'A dispute window needs ordered millisecond bounds and intervals alone.' });
            }
            body['interval_from_ms'] = startMs;
            body['interval_to_ms'] = endMs;
          }
          // A repeated requestKey answers with the request made first, so a retry cannot open a second one.
          return this.#transport.send(
            { method: 'POST', path: `/api/v1/measurements/${assertUuid(measurementId, 'measurement id')}/evidence-requests`, json: body, retryable: true },
            call,
          ) as Promise<EvidenceRequest>;
        },
        answer: async (pin, required, call) => {
          if (!Number.isSafeInteger(required) || required <= 0 || !pin.revision?.trim()) {
            throw new TandemError({ code: 'invalid_argument', message: 'A positive requirement and pinned revision are required.' });
          }
          const reply = await this.evidence.requests.get(pin.requestId, call);
          const view = makeReviewSummary(reply, pin);
          if (reply.required_direct_ms !== required || reply.purpose !== 'verification' ||
              reply.extra?.length !== 1 || reply.extra[0] !== 'answer' || reply.interval_from_ms != null ||
              reply.interval_to_ms != null || reply.details || reply.sample || reply.coverage || reply.evidence || reply.seed) {
            throw new TandemError({ code: 'invalid_response', message: 'The reply did not match the fixed question.' });
          }
          return view.state === 'ready' && reply.decision === 'approved' && reply.answer === 'established' &&
             reply.approved_until && Date.parse(reply.approved_until) > Date.now() ? 'established' : 'unresolved';
        },
        review: async (pin, call) => {
          assertUuid(pin.measurementId, 'measurement id'); assertUuid(pin.projectId, 'project id');
          if (typeof pin.revision !== 'string' || !pin.revision.trim()) {
            throw new TandemError({ code: 'invalid_argument', message: 'An expected pinned revision is required.' });
          }
          const reply = await get<EvidenceRequest>(`/api/v1/evidence-requests/${assertUuid(pin.requestId, 'evidence request id')}`, undefined, call);
          return makeReviewSummary(reply, pin);
        },
        get: async (id, call) => get<EvidenceRequest>(`/api/v1/evidence-requests/${assertUuid(id, 'evidence request id')}`, undefined, call),
      },
    };
  }

  /** Replace the token after a refresh. The SDK keeps it in memory only and never logs it. */
  setAccessToken(token: string | undefined): void {
    if (this.#accessToken !== token) this.#grantEpoch++;
    this.#accessToken = token;
  }
}
