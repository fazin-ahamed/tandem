// SPDX-License-Identifier: AGPL-3.0-only
// What an app read of the member's data, in plain words. The log holds the kind of read, never its content.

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
