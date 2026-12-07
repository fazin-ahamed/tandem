// SPDX-License-Identifier: AGPL-3.0-only
// The owner-only estimate card. It shows a hand-weighted figure without letting it borrow the authority of the
// counted one, so the labels are part of the data the card is built from, not decoration.
import type { Schemas } from './api/client.ts';

type Read = Schemas['Experimental'];
export type Card = NonNullable<Read['estimate']>;

/**
 * The card's contents, or null when there is nothing honest to show: no retained events, nothing in this range,
 * or a response whose own labels do not say experimental. A zero standing in for a missing estimate is worse
 * than an absent card.
 */
export function experimentalCard(read: Read | null | undefined): Card | null {
  const estimate = read?.estimate;
  if (!read || !estimate) return null;
  if (read.label !== 'experimental' || read.official || read.usable_for_programs) return null;
  if (!estimate.total_milliseconds && !estimate.pending_milliseconds) return null;
  return estimate;
}
