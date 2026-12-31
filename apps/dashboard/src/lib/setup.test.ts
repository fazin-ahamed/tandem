// SPDX-License-Identifier: AGPL-3.0-only
import { spawnSync } from "node:child_process";
import { chmodSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, symlinkSync, unlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { describe, expect, it } from 'vitest';
import feed from '../../static/recorder-update.txt?raw';
import shell from '../../static/install.sh?raw';
import windows from '../../static/windows.txt?raw';
import { attempt, detect, editorCommand, download, RELEASE } from './setup.ts';

describe('setup', () => {
  it('picks the system from the browser', () => {
    expect(detect('Mozilla/5.0 (Windows NT 10.0; Win64; x64)')).toBe('windows');
    expect(detect('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)')).toBe('mac');
    expect(detect('Mozilla/5.0 (X11; Linux x86_64)')).toBe('linux');
  });

  it('links directly to the Windows installer for this release', () => {
    const file = 'tandem-recorder-x86_64-pc-windows-msvc-setup.exe';
    expect(download(file)).toBe(`https://github.com/fazin-ahamed/tandem/releases/download/${RELEASE}/${file}`);
  });

  it('serves scripts that pin the release the page names', () => {
    expect(feed.split('\n')[1]).toBe(RELEASE);
    expect(shell).toContain(`version=${RELEASE}\n`);
    expect(windows).toContain(`'${RELEASE}'`);
    const hashes = new Map(feed.trim().split('\n').slice(2).map(line => {
      const [hash, file] = line.split('  ');
      return [file,hash] as const;
    }));
    // The site serves the signed release while packaging/ prepares the next one.
    // sign-update.sh checks both installer files before signing the new feed.
    expect(hashes.get('install.sh')).toMatch(/^[a-f0-9]{64}$/);
    expect(hashes.get('install.ps1')).toMatch(/^[a-f0-9]{64}$/);
    expect(shell).toContain(`expected=${hashes.get('install.sh')}\n`);
    expect(windows).toContain(`-ne '${hashes.get('install.ps1')}'`);
    const landing = readFileSync(new URL('../../../../site/index.html', import.meta.url), 'utf8');
    const links = [...landing.matchAll(/releases\/download\/([^/]+)\/(tandem-recorder-[^"]+)/g)];
    expect(links.length).toBeGreaterThanOrEqual(5);
    for (const [,version,name] of links) {
      expect(version).toBe(RELEASE);
      expect(hashes.get(name)).toMatch(/^[a-f0-9]{64}$/);
    }
  });

  it.skipIf(process.platform === 'win32')('refuses truncated installer bytes before executing them', () => {
    const home = mkdtempSync(tmpdir() + '/tandem-bootstrap-');
    try {
      writeFileSync(home+'/curl', '#!/bin/sh\nwhile [ "$1" != "-o" ]; do shift; done\necho "touch $HOME/ran" > "$2"\n',{mode:0o700});
      const result = spawnSync('sh', ['-c',shell],{env:{PATH:home+':'+process.env.PATH,HOME:home,TMPDIR:home}});
      expect(result.status).toBe(1);
      expect(result.stderr.toString()).toContain('checksum mismatch');
      expect(readdirSync(home)).toEqual(['curl']);
    } finally { rmSync(home,{recursive:true}); }
  });

  it('waits for a choice on mobile and unknown platforms', () => {
    for (const ua of ['Linux Android', 'iPhone like Mac OS', 'iPad', 'CrOS', 'other']) expect(detect(ua)).toBeNull();
    expect(detect('Macintosh', 5)).toBeNull();
  });

  it('uses a hidden prompt and the same isolated updater on Windows', () => {
    const command = editorCommand('windows', 'https://t/api');
    expect(command).toContain('getpass.getpass');
    expect(command).toContain('py -3 -I -');
    expect(command).not.toContain('Copy-Item');
  });

  it.skipIf(process.platform === 'win32')('runs the generated shell command in a disposable home and keeps every backup', () => {
    const home = mkdtempSync(tmpdir() + '/tandem-editor-');
    const file = home + '/.wakatime.cfg';
    const read = () => readFileSync(file, 'utf8');
    const run = (interrupt=false) => {
      // Supply a synthetic key instead of requiring a terminal for getpass.
      const script = editorCommand('linux', 'https://t/api')
        .replace('getpass.getpass("Paste your Tandem editor key: ")', '"test-key"')
        .replace('os.replace(name, path)', interrupt ? 'raise SystemExit(7)' : 'os.replace(name, path)');
      return spawnSync('sh', ['-c',script], { env: { HOME:home, PATH:process.env.PATH } }).status;
    };
    try {
      expect(run()).toBe(0);
      expect(read()).toBe('[settings]\napi_url = https://t/api\napi_key = test-key\n');
      expect(statSync(file).mode & 0o777).toBe(0o600);
      const original = '; hello\r\n[settings]\r\napi_key = old  # note\r\nexclude =\r\n    secret/*\r\n[projectmap]\r\napi_key = unrelated';
      writeFileSync(file, original);
      writeFileSync(file+'.bak', 'older');
      expect(run()).toBe(0);
      const next = read();
      expect(next).toBe(original.replace('[settings]', '[settings]\r\napi_url = https://t/api').replace('old  ', 'test-key  '));
      expect(readFileSync(file+'.bak','utf8')).toBe('older');
      expect(readFileSync(file+'.bak.1','utf8')).toBe(original);
      expect(run()).toBe(0);
      expect(read()).toBe(next);
      expect(readdirSync(home)).toHaveLength(3);
      writeFileSync(file,original);
      expect(run(true)).toBe(7);
      expect(read()).toBe(original);
      const bad = '[settings]\n[settings]';
      writeFileSync(file,bad);
      expect(run()).not.toBe(0);
      expect(read()).toBe(bad);
      writeFileSync(file,original);
      chmodSync(file,0o400);
      expect(run()).not.toBe(0);
      unlinkSync(file);
      symlinkSync(file+'.bak',file);
      expect(run()).not.toBe(0);
      expect(read()).toBe('older');
    } finally { rmSync(home, {recursive:true}); }
  });
});

describe('a setup attempt', () => {
  const stamp = '2026-01-01T00:00:00Z';
  const approval = {id:'mine', label:'Laptop', account:'a', issued:0, expires:120000};
  const device = (id: string, platform='linux') => ({ id, label:'Laptop', platform, created_at:stamp, last_seen_at:null });
  const health = (id: string, at?:string) => ({ id, label:'Laptop', kind:'computer', os:'linux', last_reported_at:stamp, last_activity_at:at, sources:[] });
  const list = [device('mine'),device('other')];
  const reports = [health('other',stamp),health('mine',stamp)];

  it('ties success to one explicit browser approval and the authenticated account', () => {
    expect(attempt(undefined,'a',10,list,reports).state).toBe('waiting');
    expect(attempt(approval,'b',10,list,reports).state).toBe('waiting');
    expect(attempt(approval,'a',10,[device('other')],reports).state).toBe('approved');
    expect(attempt(approval,'a',10,[device('mine','wakatime')],reports).state).toBe('approved');
    expect(attempt(approval,'a',10,list,reports)).toEqual({state:'active',label:'Laptop',id:'mine'});
  });
  it('waits through health-only and stale events and stops on expiry or revocation', () => {
    for (const at of [undefined,'invalid','2025-12-01T00:00:00Z']) {
      expect(attempt(approval,'a',10,list,[reports[0],health('mine',at)]).state).toBe('paired');
    }
    expect(attempt(approval,'a',120000,[],reports).state).toBe('expired');
    expect(attempt(approval,'a',120000,list,reports).state).toBe('active');
    expect(attempt(approval,'a',1800000,list,reports).state).toBe('expired');
  });
});
