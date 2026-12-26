import { installTrial } from '../lib/t3';
import { browser } from 'wxt/browser';
import { defineContentScript } from 'wxt/utils/define-content-script';
import { BEAT_INTERVAL_MS, INTERACTION_EVENTS, LOCAL_MATCHES, buildBeat, isCountedInteraction } from '../lib/probe';

// Runs on localhost pages (static) and on granted docs/AI sites (registered by the background).
// It reads no page content. It only keeps the time of the last trusted interaction and reports focus.
export default defineContentScript({
  matches: [...LOCAL_MATCHES],
  runAt: 'document_idle',
  allFrames: false,
  main() {
    installTrial();
    const pageId = crypto.randomUUID();
    let lastInteraction: number | null = null;

    const onInteraction = (event: Event) => {
      if (isCountedInteraction(event.type, event.isTrusted)) lastInteraction = Date.now();
    };
    for (const type of INTERACTION_EVENTS) {
      window.addEventListener(type, onInteraction, { capture: true, passive: true });
    }

    const beat = () => {
      const visible = document.visibilityState === 'visible';
      const focused = visible && document.hasFocus();
      void browser.runtime
        .sendMessage(buildBeat({ pageId, visible, focused, lastInteraction }))
        .catch(() => undefined);
    };

    // Steady beats only while focused. A beat on every focus change ends a run promptly.
    window.setInterval(() => {
      if (document.visibilityState === 'visible' && document.hasFocus()) beat();
    }, BEAT_INTERVAL_MS);
    window.addEventListener('focus', beat);
    window.addEventListener('blur', beat);
    document.addEventListener('visibilitychange', beat);
    beat();
  },
});
