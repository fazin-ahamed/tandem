// SPDX-License-Identifier: AGPL-3.0-only
// What an app may read, and what it did read, in plain words. The log holds the kind of read, never its content.

const READS: Record<string, string> = {
  'profile.read': 'read your profile',
  'projects.read': 'listed your projects',
  'project.read': 'read a project',
  'time.read': 'read your hours',
  'days.read': 'read your daily hours',
  'evidence.read': 'read why time counted',
  'evidence.request': 'asked for evidence about a figure it pinned',
  'analytics.read': 'read agent runtime',
  'measurement.create': 'pinned a figure of your hours',
  'measurement.read': 'read a pinned figure',
};

export const readLabel = (action: string): string => READS[action] ?? 'read your data';

// The permissions the server grants. Its own fuller wording is on the page where the member allows them.
const SCOPES: Record<string, string> = {
  'profile:read': 'your name',
  'projects:read': 'your projects',
  'time:read': 'your hours',
  'measurements:create': 'saved records of your hours',
  'analytics:read': 'agent runtime',
  'evidence:read': 'why time counted',
  'evidence:continuity': 'a check for gaps before a saved window',
  'identity:read': 'your Hack Club account',
};

/** What a connected app may see. A permission this page doesn't know keeps its own name. */
export const scopesLabel = (scopes: string[]): string => scopes.map((s) => SCOPES[s] ?? s).join(', ');
