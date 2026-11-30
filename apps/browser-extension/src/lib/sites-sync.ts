import { browser } from 'wxt/browser';
import { RESEARCH_SITES, originPattern } from './sites';

export const SITE_SCRIPT_PREFIX = 'tandem-site-';

/**
 * Makes content script registration match the granted site permissions. Registration persists across
 * restarts, so this runs at startup and whenever a site permission is added or removed.
 */
export async function syncSiteScripts(): Promise<void> {
  const file = browser.runtime.getManifest().content_scripts?.[0]?.js?.[0];
  if (!file) return;
  const ids = RESEARCH_SITES.map((site) => `${SITE_SCRIPT_PREFIX}${site.host}`);
  const registered = new Set(
    (await browser.scripting.getRegisteredContentScripts({ ids })).map((script) => script.id),
  );
  for (const site of RESEARCH_SITES) {
    const id = `${SITE_SCRIPT_PREFIX}${site.host}`;
    const granted = await browser.permissions.contains({ origins: [originPattern(site.host)] });
    if (granted && !registered.has(id)) {
      await browser.scripting.registerContentScripts([
        { id, matches: [originPattern(site.host)], js: [file], runAt: 'document_idle', allFrames: false },
      ]);
    } else if (!granted && registered.has(id)) {
      await browser.scripting.unregisterContentScripts({ ids: [id] });
    }
  }
}
