// SPDX-License-Identifier: AGPL-3.0-only
import type { components } from './generated/schema.js';

// Response shapes come from apps/dashboard/openapi.json via `pnpm generate`. Do not hand-edit those types.
type Schemas = components['schemas'];

export type Me = Schemas['Me'];
export type Project = Schemas['Project'];
export type TimeResult = Schemas['TimeResult'];
export type Days = Schemas['Days'];
export type Day = Schemas['Day'];
export type Measurement = Schemas['Measurement'];
export type Evidence = Schemas['Evidence'];
export type EvidenceRequest = Schemas['EvidenceRequest'];
export type ReasonCount = Schemas['ReasonCount'];
export type Analytics = Schemas['Analytics'];
export type WebhookDelivery = Schemas['Delivery'];

/** The scopes the server issues (crates/server/src/auth.rs SCOPES). Anything else is refused by the server. */
export const SCOPES = [
  'profile:read',
  'projects:read',
  'time:read',
  'measurements:create',
  'analytics:read',
  'evidence:read',
  'identity:read',
] as const;

// Keep optional pilot permission out of the standard list even when a client requests every standard scope.
export type Scope = (typeof SCOPES)[number] | 'evidence:continuity';

/**
 * A half-open range [from, to). `to` is excluded. Strings must be RFC 3339 with a time and offset,
 * for example `2026-11-01T00:00:00Z`. Date objects are converted to UTC.
 */
export interface Window {
  from: Date | string;
  to: Date | string;
}

export interface CallOptions {
  signal?: AbortSignal;
  /** Per attempt. Overrides the client default. */
  timeoutMs?: number;
}
