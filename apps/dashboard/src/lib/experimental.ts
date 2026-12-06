// SPDX-License-Identifier: AGPL-3.0-only
// The owner-only comparison card. Its one job is to show a learned figure without letting it borrow the
// authority of the counted one, so the labels are part of the data the card is built from, not decoration.
import { duration } from './format.ts';
import type { Schemas } from './api/client.ts';

type Read = Schemas['Experimental'];
type Shadow = NonNullable<Read['learned']>;

export type Card = {
  /** The shadow figure, in its own fields. Never a strict figure with a new name. */
  figure: Shadow;
  /** Where the experiment moved away from the counted figure, in milliseconds. Zero means the baseline agreed. */
  gap: number;
  /** How much of the owned mass was credited, as whole percent. */
  credited: number;
  /** Whether a trained, approved release decided, or only the built-in rule. */
  learned: boolean;
};

/**
 * The card's contents, or null when there is nothing honest to show: no pass yet, no figure for this project,
 * or a response whose own labels do not say experimental. A zero standing in for a missing estimate is worse
 * than an absent card, and a figure shown without its label is the mistake the whole route exists to avoid.
 */
export function experimentalCard(read: Read | null | undefined): Card | null {
  const figure = read?.learned;
  if (!read || !figure) return null;
  if (read.label !== 'experimental' || read.official || read.usable_for_programs) return null;
  return {
    figure,
    gap: figure.total_milliseconds - read.strict.total_milliseconds,
    credited: Math.round(figure.credited_ppm / 10_000),
    learned: figure.release.learned_model,
  };
}

/** The sign-aware difference, phrased as the distance from the counted figure rather than as a second total. */
export function gapWords(gap: number): string {
  if (!gap) return 'the same number as the figure above';
  const size = duration(Math.abs(gap) / 1000);
  return `${gap > 0 ? size + ' more' : size + ' less'} than the figure above`;
}

/** Which frozen decision produced the figure, said plainly. */
export function releaseWords(card: Card): string {
  if (card.learned) return `A trained release (${card.figure.release.release_digest.slice(0, 12)}…) decided it, at ${card.figure.revision}.`;
  return `No trained release has been approved yet, so the current counting rule decided it (${card.figure.release.fallback_reason ?? 'no_release'}).`;
}
