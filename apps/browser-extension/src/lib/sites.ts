// Which pages count, decided by exact host (and path prefix where given). Never substring matching.

export const LOCAL_HOSTS = ['localhost', '127.0.0.1', '[::1]'] as const;

/** The recorder's own local pages live in this port range; they are not previews. */
export const RECORDER_PORTS = { first: 8765, last: 8784 } as const;

export type ResearchSite = {
  host: string;
  category: 'docs' | 'ai_chat';
  /** When set, only paths equal to or below one of these prefixes count. */
  pathPrefixes?: readonly string[];
  /** Plain-language label shown in the popup. */
  label: string;
};

export const RESEARCH_SITES: readonly ResearchSite[] = [
  { host: 'developer.mozilla.org', category: 'docs', label: 'MDN Web Docs' },
  { host: 'docs.rs', category: 'docs', label: 'docs.rs' },
  { host: 'doc.rust-lang.org', category: 'docs', label: 'Rust std docs' },
  { host: 'docs.python.org', category: 'docs', label: 'Python docs' },
  { host: 'nodejs.org', category: 'docs', pathPrefixes: ['/docs', '/en/docs'], label: 'Node.js docs' },
  { host: 'svelte.dev', category: 'docs', label: 'Svelte docs' },
  { host: 'react.dev', category: 'docs', label: 'React docs' },
  { host: 'devdocs.io', category: 'docs', label: 'DevDocs' },
  { host: 'stackoverflow.com', category: 'docs', label: 'Stack Overflow' },
  { host: 'docs.github.com', category: 'docs', label: 'GitHub Docs' },
  { host: 'claude.ai', category: 'ai_chat', label: 'Claude' },
  { host: 'chatgpt.com', category: 'ai_chat', label: 'ChatGPT' },
  { host: 'gemini.google.com', category: 'ai_chat', label: 'Gemini' },
];

export type PageMatch =
  | { kind: 'preview'; port: number }
  | { kind: 'research'; category: 'docs' | 'ai_chat'; host: string };

/** Classifies a page URL. Returns null for anything not counted. The URL itself is never kept or sent. */
export function matchPage(rawUrl: string): PageMatch | null {
  let url: URL;
  try {
    url = new URL(rawUrl);
  } catch {
    return null;
  }
  if (url.protocol === 'http:' || url.protocol === 'https:') {
    if ((LOCAL_HOSTS as readonly string[]).includes(url.hostname)) {
      const port = url.port === '' ? (url.protocol === 'https:' ? 443 : 80) : Number(url.port);
      if (isRecorderPort(port)) return null;
      return { kind: 'preview', port };
    }
  }
  if (url.protocol !== 'https:') return null;
  const site = RESEARCH_SITES.find((candidate) => candidate.host === url.hostname);
  if (!site) return null;
  if (site.pathPrefixes && !site.pathPrefixes.some((prefix) => pathWithin(url.pathname, prefix))) return null;
  return { kind: 'research', category: site.category, host: site.host };
}

export function isRecorderPort(port: number): boolean {
  return port >= RECORDER_PORTS.first && port <= RECORDER_PORTS.last;
}

function pathWithin(pathname: string, prefix: string): boolean {
  return pathname === prefix || pathname.startsWith(prefix.endsWith('/') ? prefix : `${prefix}/`);
}

export function originPattern(host: string): string {
  return `https://${host}/*`;
}
