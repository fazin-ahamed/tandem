// SPDX-License-Identifier: AGPL-3.0-only

/** Codes the server sends (problem+json `code`, or RFC 6749 `error`), plus codes this SDK raises itself. */
export type KnownErrorCode =
  // server, application/problem+json
  | 'invalid_request'
  | 'unauthorized'
  | 'forbidden'
  | 'not_found'
  | 'rate_limited'
  | 'unavailable'
  | 'revision_changed'
  | 'idempotency_mismatch'
  // server, OAuth token and revoke endpoints (RFC 6749 bodies)
  | 'invalid_client'
  | 'invalid_grant'
  | 'unsupported_grant_type'
  | 'access_denied'
  // raised by this SDK
  | 'authorization_changed'
  | 'http_error'
  | 'invalid_response'
  | 'timeout'
  | 'network'
  | 'aborted'
  | 'redirect_refused'
  | 'insecure_base_url'
  | 'invalid_argument'
  | 'no_access_token'
  | 'browser_refused'
  | 'signature_missing'
  | 'signature_invalid'
  | 'timestamp_out_of_window'
  | 'raw_body_required'
  | 'delivery_mismatch'
  | 'invalid_event';

/** `(string & {})` keeps unknown future server codes typed as strings without losing autocomplete. */
export type TandemErrorCode = KnownErrorCode | (string & {});

export interface TandemErrorInit {
  code: TandemErrorCode;
  message: string;
  status?: number | undefined;
  requestId?: string | undefined;
  retryAfterSeconds?: number | undefined;
  cause?: unknown;
}

/**
 * Every failure the SDK reports. `code` is stable; `message` never contains tokens, secrets or request bodies.
 * `requestId` is set only when the response carried an `x-request-id` header (the server does not send one today).
 */
export class TandemError extends Error {
  readonly code: TandemErrorCode;
  readonly status: number | undefined;
  readonly requestId: string | undefined;
  readonly retryAfterSeconds: number | undefined;

  constructor(init: TandemErrorInit) {
    super(init.message, init.cause === undefined ? undefined : { cause: init.cause });
    this.name = 'TandemError';
    this.code = init.code;
    this.status = init.status;
    this.requestId = init.requestId;
    this.retryAfterSeconds = init.retryAfterSeconds;
  }
}
