// Web sends timing only. With separate local task consent, Desktop also sends
// opaque route IDs to the recorder on loopback. No text or key values are sent.
export type Surface = 'compose' | 'reply' | 'diff';
export type Request = {
  v: 1;
  type: 'recovery';
  kind: Surface;
  at: number;
  target?: { environment: string; thread: string; subject: string };
  finish?: { token: string; elapsed_ms: number; active_ms: number; submitted_ms?: number; link_only?: true };
};

// Estimate only the short gaps between distinct interactions on the same subject.
// Return a duration constraint rather than assigning those gaps to wall-clock positions.
export class Burst {
  private last: number;
  private active = 0;
  private count = 1;
  constructor(readonly kind: Surface, readonly start: number, readonly at: number) {
    this.last = start;
  }
  next(now: number, wall: number): 'restart' | 'ignore' | 'continue' | 'close' {
    const gap = now - this.last;
    const elapsed = now - this.start;
    if (gap < 0 || gap > 5000 || elapsed > 15000 || Math.abs(wall - this.at - elapsed) > 250) return 'restart';
    if (gap < 300) return 'ignore';
    this.active += Math.min(gap, this.kind === 'compose' ? 1500 : 2500);
    this.last = now;
    this.count++;
    return elapsed >= 10000 ? 'close' : 'continue';
  }
  ready(): boolean {
    return this.count >= 3 && this.last - this.start >= 2000 && this.active >= 1000;
  }
  finish(token: string): Request | null {
    const elapsed = this.last - this.start;
    if (!this.ready()) return null;
    return { v: 1, type: 'recovery', kind: this.kind, at: this.at,
      finish: { token, elapsed_ms: elapsed, active_ms: this.active } };
  }
}

export function deliberate(event: Event): boolean {
  if (!event.isTrusted) return false;
  if (event.type === 'input') {
    // Ignore paste, drop, completion, replacement and synthetic dispatch.
    return ['insertText', 'insertCompositionText', 'deleteContentBackward', 'deleteContentForward']
      .includes((event as InputEvent).inputType);
  }
  if (event.type === 'keydown') {
    const key = event as KeyboardEvent;
    return !key.repeat && !key.isComposing && !key.altKey && !key.metaKey && !key.ctrlKey &&
      ['ArrowDown','ArrowUp','PageDown','PageUp','Home','End'].includes(key.key);
  }
  if (event.type === 'wheel') return !(event as WheelEvent).ctrlKey;
  return event.type === 'pointerup' && (event as PointerEvent).button === 0;
}

// Only the selected chat route. Environment identifiers can contain encoded
// delimiters. Do not fall back to an active sidebar row or a previous thread.
export function selectedThread(path: string): { environment: string; thread: string } | undefined {
  const route = /^\/([^/?#]+)\/([^/?#]+)\/?$/.exec(path.split(/[?#]/, 1)[0]!);
  if (!route || route[1] === 'draft' || route[1] === 'new') return;
  try {
    const environment = decodeURIComponent(route[1]!);
    if (!/^[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}$/i.test(environment)) return;
    const id = decodeURIComponent(route[2]!);
    if (/^[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}$/i.test(id) ||
        /^thread:[a-zA-Z0-9:%_-]{17,233}$/.test(id)) return {environment, thread:id};
  } catch { /* Malformed paths carry no identity. */ }
}
