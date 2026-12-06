// SPDX-License-Identifier: AGPL-3.0-only
import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import live from '../../openapi.json';
import {
  authList,
  fields,
  groups,
  lines,
  matches,
  runs,
  typeName,
  type Doc,
} from './docs.ts';

const doc: Doc = {
  paths: {
    '/api/v1/projects': {
      get: {
        tags: ['projects'],
        operationId: 'list_projects',
        summary: 'Your projects, `created_at` last.\nArchived ones are included.',
        responses: {
          '200': {
            description: '',
            content: { 'application/json': { schema: { type: 'array', items: { $ref: '#/components/schemas/Project' } } } },
          },
        },
        security: [{ session: [] }, { oauth: ['projects:read'] }],
      },
      post: {
        tags: ['projects'],
        operationId: 'create_project',
        requestBody: {
          required: true,
          content: { 'application/json': { schema: { $ref: '#/components/schemas/NewProject' } } },
        },
        responses: { '201': { description: '', content: { 'application/json': { schema: { $ref: '#/components/schemas/Project' } } } } },
        security: [{ session: [] }],
      },
    },
    '/api/compat/wakatime/v1/users/current': {
      get: { tags: ['compat'], operationId: 'this_user', responses: { '200': { description: '' } }, security: [{ wakatime: [] }] },
    },
  },
  components: {
    schemas: {
      Project: {
        type: 'object',
        required: ['id', 'name'],
        properties: {
          id: { type: 'string', format: 'uuid' },
          name: { type: 'string', description: 'What you called it.' },
          archived_at: { type: ['string', 'null'], format: 'date-time', description: 'Set once archived.' },
          status: { type: 'string', enum: ['active', 'archived'] },
          secret: { type: 'string' },
        },
      },
      NewProject: { type: 'object', required: ['name'], properties: { name: { type: 'string' } } },
    },
  },
};

describe('the reference renderer', () => {
  it('keeps a description as text, ticks as code, and lines as lines', () => {
    expect(runs('a `b` c')).toEqual([{ text: 'a ', code: false }, { text: 'b', code: true }, { text: ' c', code: false }]);
    expect(lines('<img src=x onerror=alert(1)> `code`')[0]).toEqual([
      { text: '<img src=x onerror=alert(1)> ', code: false },
      { text: 'code', code: true },
    ]);
    expect(lines('one.\n\ntwo.').length).toBe(2);
    expect(lines('')[0]).toBeUndefined();
  });

  it('names a type the way a reader would say it', () => {
    expect(typeName({ $ref: '#/components/schemas/Project' })).toBe('Project');
    expect(typeName({ type: 'array', items: { $ref: '#/components/schemas/Project' } })).toBe('array of Project');
    expect(typeName({ type: ['string', 'null'], format: 'date-time' })).toBe('string (date-time) or null');
    expect(typeName({ type: 'integer', format: 'int64' })).toBe('integer (int64)');
    expect(typeName({ type: 'string', enum: ['active', 'archived'] })).toBe('"active" · "archived"');
    expect(typeName(undefined)).toBe('no content');
  });

  it('says who may call, in the words the rest of the dashboard uses', () => {
    expect(authList([{ session: [] }, { oauth: ['time:read', 'projects:read'] }])).toEqual([
      'Signed in',
      'OAuth time:read projects:read',
    ]);
    expect(authList([{ wakatime: [] }])).toEqual(['WakaTime key']);
    expect(authList([])).toEqual(['No sign-in needed']);
  });

  it('groups every route by its tag and links only types the document defines', () => {
    const built = groups(doc);
    expect(built.map((g) => g.tag)).toEqual(['projects', 'compat']);
    expect(built[0].title).toBe('Projects');
    expect(built[1].title).toBe('WakaTime compatibility');
    expect(built[0].entries.map((e) => e.key)).toEqual(['get /api/v1/projects', 'post /api/v1/projects']);
    expect(built[0].entries[0].types).toEqual(['Project']);
    expect(built[0].entries[1].body).toBe('NewProject');
    expect(built[0].entries[1].bodyRequired).toBe(true);
    // A route with no JSON body still gets its own card, and no invented type names.
    expect(built[1].entries[0].types).toEqual([]);
    expect(built[1].entries[0].responses[0]).toEqual({ status: '200', type: 'no content', note: '' });
  });

  it('lists a type with what is required and what it means', () => {
    const project = fields(doc, 'Project');
    expect(project.map((f) => f.name)).toEqual(['id', 'name', 'archived_at', 'status', 'secret']);
    expect(project.find((f) => f.name === 'archived_at')).toEqual({
      name: 'archived_at',
      type: 'string (date-time) or null',
      required: false,
      note: 'Set once archived.',
    });
    expect(project.find((f) => f.name === 'id')?.required).toBe(true);
    expect(fields(doc, 'Missing')).toEqual([]);
  });

  it('finds a route by path, word in its prose, or the credential it needs', () => {
    const [projects] = groups(doc);
    expect(matches(projects.entries[0], 'LIST')).toBe(true);
    expect(matches(projects.entries[0], 'archived included')).toBe(true);
    expect(matches(projects.entries[0], 'oauth projects:read')).toBe(true);
    expect(matches(projects.entries[0], 'heartbeat')).toBe(false);
    expect(matches(projects.entries[0], '   ')).toBe(true);
  });

  it('has a heading and a sentence for every tag the server uses', () => {
    const built = groups(live as unknown as Doc);
    expect(built.length).toBeGreaterThan(1);
    for (const group of built) {
      // A missing entry would show the raw tag key, and no blurb under it.
      expect(group.title, `tag ${group.tag} has no title`).not.toBe(group.tag);
      expect(group.blurb, `tag ${group.tag} has no blurb`).not.toBe('');
      expect(group.entries.length, `tag ${group.tag} is empty`).toBeGreaterThan(0);
    }
  });

  it('gives every row on the page a key of its own', () => {
    // The page keys its rows by name or status, so two routes or fields that read alike would throw while rendering.
    // Prose is the exception: it is keyed by position, because a description repeats a word across two spans.
    expect(runs('one `two`, three `four`, five')).toEqual([
      { text: 'one ', code: false },
      { text: 'two', code: true },
      { text: ', three ', code: false },
      { text: 'four', code: true },
      { text: ', five', code: false },
    ]);
    const dupes: string[] = [];
    const seen = (where: string, keys: string[]) => {
      const twice = keys.filter((k, i) => keys.indexOf(k) !== i);
      if (twice.length) dupes.push(`${where}: ${[...new Set(twice)].join(', ')}`);
    };
    for (const group of groups(live as unknown as Doc)) {
      for (const entry of group.entries) {
        seen(`${entry.key} params`, entry.params.map((p) => p.name + p.where));
        seen(`${entry.key} responses`, entry.responses.map((r) => r.status));
        seen(`${entry.key} needs`, entry.auth);
        seen(`${entry.key} types`, entry.types);
        for (const name of entry.types) {
          seen(`${entry.key} ${name}`, fields(live as unknown as Doc, name).map((f) => f.name));
        }
      }
    }
    expect(dupes).toEqual([]);
  });
});

describe('the reference page under the app policy', () => {
  const source = (path: string) => readFileSync(new URL(path, import.meta.url), 'utf8');

  it('asks the build for no script or connect exception', () => {
    const config = source('../../vite.config.ts');
    expect(config).toContain("mode: 'hash'");
    expect(config).toContain("'script-src': ['self']");
    expect(config).not.toMatch(/'script-src':\s*\[[^\]]*unsafe-/);
    expect(config).not.toMatch(/'connect-src':\s*\[[^\]]*(unsafe|https?:|cdn)/i);
    expect(config).not.toMatch(/'default-src':\s*\[[^\]]*unsafe-/);
  });

  it('renders text rather than html, so a description cannot run anything', () => {
    for (const file of ['./docs.ts', '../routes/docs/+page.svelte']) {
      const text = source(file);
      expect(text, file).not.toContain('{@html');
      expect(text, file).not.toContain('innerHTML');
      expect(text, file).not.toMatch(/document\.write|eval\(/);
    }
  });

  it('reads the document the server itself serves, from this origin only', () => {
    const paths = Object.keys((live as unknown as Doc).paths ?? {});
    for (const path of paths) expect(path.startsWith('/api/'), path).toBe(true);
    // The checked-in copy is the current one: a route added this pass has to be in it.
    expect(paths).toContain('/api/compat/wakatime/v1/users/current/durations');
    expect(paths).toContain('/api/compat/wakatime/v1/users/current/all_time_since_today');
    expect(paths).toContain('/api/v1/evidence-requests/{id}/decision');
  });
});
