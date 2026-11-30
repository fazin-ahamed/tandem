import type { UserManifest } from 'wxt';
import { LOCAL_MATCHES } from './lib/probe';
import { RESEARCH_SITES, originPattern } from './lib/sites';

export const EXTENSION_VERSION = '0.1.0';
export const FIREFOX_ID = 'tandem@fazin.surf';

/**
 * Public Chrome/Edge key (SubjectPublicKeyInfo, DER, base64). It is not a secret: it fixes the extension ID to
 * mckigbklgahfapgccbfcojpppngappjd, which the recorder's native host manifest allows.
 */
export const CHROME_PUBLIC_KEY =
  'MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAv7ZTJqFP+PDkRkuDctGD2Gg6YfaWoGQ1G6j2uNboC4+mBHnWceVM4s+eolSoMW3RIxRv3bS1kZD22bPuzunpRSnUgRW9Q17bqqG3TDshd3DQK3mennvVqOwQ6rhHma1eQJ3yti2rgw9iKcNQVk+aVwC/SzQtPCPeF9hFb6Gz5ADkicxYMxqfs1ZsDEkNq/GPlP5iJVXjwA2STkMjl8Abn08SvXcIzmD6WhpPEyQBHFa1ccZSBI6LQm+fZ2IX7qXulZmmPNYrQpa5FEMdRKh0pxMSB/MroP2VfZPo4vUsUvu012mO5apkxbDMOtHxkynKd9E4mkgjhiqfVqyHZU8XfwIDAQAB';

export const CHROME_EXTENSION_ID = 'mckigbklgahfapgccbfcojpppngappjd';

/** The only extension-level permissions. Site access is optional and granted per site by the person. */
export const PERMISSIONS = ['nativeMessaging', 'storage', 'scripting', 'permissions'] as const;

export function buildManifest(target: 'chromium' | 'firefox'): UserManifest {
  const manifest: UserManifest = {
    name: 'Tandem',
    version: EXTENSION_VERSION,
    description: 'Tells the Tandem recorder on this computer when you test a localhost preview or read development docs.',
    permissions: [...PERMISSIONS],
    host_permissions: [...LOCAL_MATCHES],
    optional_host_permissions: RESEARCH_SITES.map((site) => originPattern(site.host)),
    content_security_policy: { extension_pages: "script-src 'self'; object-src 'none';" },
  };
  if (target === 'chromium') {
    manifest.key = CHROME_PUBLIC_KEY;
    // Never runs in private windows, even if the person allows extensions there.
    manifest.incognito = 'not_allowed';
  } else {
    manifest.browser_specific_settings = {
      gecko: { id: FIREFOX_ID, data_collection_permissions: { required: ['none'] } },
    };
  }
  return manifest;
}
