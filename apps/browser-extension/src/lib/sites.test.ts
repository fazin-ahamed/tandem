import { describe, expect, it } from 'vitest';
import { RESEARCH_SITES, matchPage } from './sites';

describe('matchPage: localhost previews', () => {
  it('counts http and https localhost, 127.0.0.1 and [::1] with their port', () => {
    expect(matchPage('http://localhost:5173/app')).toEqual({ kind: 'preview', port: 5173 });
    expect(matchPage('https://localhost:8443/')).toEqual({ kind: 'preview', port: 8443 });
    expect(matchPage('http://127.0.0.1:3000/')).toEqual({ kind: 'preview', port: 3000 });
    expect(matchPage('http://[::1]:4200/x?y=1#z')).toEqual({ kind: 'preview', port: 4200 });
  });

  it('uses the default port when none is written', () => {
    expect(matchPage('http://localhost/')).toEqual({ kind: 'preview', port: 80 });
    expect(matchPage('https://localhost/')).toEqual({ kind: 'preview', port: 443 });
  });

  it('rejects lookalike and suffixed local hosts', () => {
    for (const url of [
      'http://localhost.evil.example:5173/',
      'http://evil.localhost:5173/',
      'http://127.0.0.1.nip.io:5173/',
      'http://127.0.0.2:5173/',
      'http://xlocalhost:5173/',
      'http://localhost@evil.example:5173/',
    ]) {
      expect(matchPage(url), url).toBeNull();
    }
  });

  it('does not count the recorder own pages (8765 to 8784) but counts the next port', () => {
    expect(matchPage('http://localhost:8765/')).toBeNull();
    expect(matchPage('http://127.0.0.1:8784/')).toBeNull();
    expect(matchPage('http://localhost:8785/')).toEqual({ kind: 'preview', port: 8785 });
    expect(matchPage('http://localhost:8764/')).toEqual({ kind: 'preview', port: 8764 });
  });

  it('ignores other schemes', () => {
    expect(matchPage('file://localhost/home/user/index.html')).toBeNull();
    expect(matchPage('chrome://extensions/')).toBeNull();
    expect(matchPage('javascript:alert(1)')).toBeNull();
    expect(matchPage('ws://localhost:5173/')).toBeNull();
    expect(matchPage('not a url')).toBeNull();
  });
});

describe('matchPage: research sites', () => {
  it('matches every listed documentation and AI host by exact host, over https only', () => {
    for (const site of RESEARCH_SITES) {
      const path = site.pathPrefixes ? site.pathPrefixes[0] : '/';
      expect(matchPage(`https://${site.host}${path}`), site.host).toEqual({
        kind: 'research',
        category: site.category,
        host: site.host,
      });
    }
    expect(matchPage('https://docs.rs/serde')).toEqual({ kind: 'research', category: 'docs', host: 'docs.rs' });
    expect(matchPage('https://claude.ai/chat/abc')).toEqual({ kind: 'research', category: 'ai_chat', host: 'claude.ai' });
    expect(matchPage('http://docs.rs/serde')).toBeNull();
  });

  it('rejects lookalike hosts instead of substring matches', () => {
    for (const url of [
      'https://docs.rs.evil.example/',
      'https://evil-docs.rs/',
      'https://notdocs.rs/',
      'https://claude.ai.attacker.example/',
      'https://attacker.example/claude.ai',
      'https://chatgpt.com.evil.example/',
      'https://gemini.google.com.evil.example/',
      'https://stackoverflow.company.example/',
      'https://claude.ai@attacker.example/',
      'https://developer.mozilla.org.evil.example/en-US/docs',
      'https://www.react.dev/',
    ]) {
      expect(matchPage(url), url).toBeNull();
    }
  });

  it('applies path prefixes where a site has them, on whole segments only', () => {
    expect(matchPage('https://nodejs.org/docs/latest/api/fs.html')).toEqual({ kind: 'research', category: 'docs', host: 'nodejs.org' });
    expect(matchPage('https://nodejs.org/en/docs')).toEqual({ kind: 'research', category: 'docs', host: 'nodejs.org' });
    expect(matchPage('https://nodejs.org/docs')).not.toBeNull();
    expect(matchPage('https://nodejs.org/docsfake/x')).toBeNull();
    expect(matchPage('https://nodejs.org/download')).toBeNull();
    expect(matchPage('https://nodejs.org/')).toBeNull();
  });
});
