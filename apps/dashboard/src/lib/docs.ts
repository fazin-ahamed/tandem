// SPDX-License-Identifier: AGPL-3.0-only
// The server's own OpenAPI document, turned into a reference a person can read. The document is data and nothing here
// builds markup from it: a description containing `<script>` shows up as that text, so the page needs no sanitizer and
// stays inside the content security policy the whole dashboard runs under.

export type Schema = {
  type?: string | string[];
  format?: string;
  $ref?: string;
  items?: Schema;
  enum?: (string | number | boolean | null)[];
  description?: string;
  properties?: Record<string, Schema>;
  required?: string[];
  additionalProperties?: Schema | boolean;
  anyOf?: Schema[];
  oneOf?: Schema[];
  nullable?: boolean;
};

/** A stretch of description: either plain words or a name written in ticks. */
export type Run = { text: string; code: boolean };

export type Parameter = {
  name: string;
  in: string;
  required?: boolean;
  description?: string;
  schema?: Schema;
};

export type RawOperation = {
  tags?: string[];
  operationId?: string;
  summary?: string;
  description?: string;
  parameters?: Parameter[];
  requestBody?: { required?: boolean; content?: Record<string, { schema?: Schema }> };
  responses?: Record<string, { description?: string; content?: Record<string, { schema?: Schema }> }>;
  security?: Record<string, string[]>[];
};

export type Doc = {
  paths?: Record<string, Record<string, RawOperation>>;
  components?: { schemas?: Record<string, Schema> };
};

const METHODS = ['get', 'post', 'put', 'patch', 'delete'];

/** `a word in ticks` becomes one code run. Everything else stays ordinary text, however it is spelled. */
export function runs(text: string): Run[] {
  const out: Run[] = [];
  for (const [i, part] of text.split('`').entries()) {
    if (part) out.push({ text: part, code: i % 2 === 1 });
  }
  return out;
}

/** One run list per line, since a Rust doc comment keeps its line breaks. */
export function lines(text: string): Run[][] {
  return text
    .split('\n')
    .map(runs)
    .filter((line) => line.length);
}

/** The name a `$ref` points at, which is the type's key under `components/schemas`. */
export function refName(schema?: Schema): string {
  return schema?.$ref?.split('/').pop() ?? '';
}

/** A type said shortly: `array of TimeResult`, `string or null`, `integer (int64)`. */
export function typeName(schema?: Schema): string {
  if (!schema) return 'no content';
  if (schema.$ref) return refName(schema);
  const either = schema.anyOf ?? schema.oneOf;
  if (either?.length) {
    const named = either.map(typeName);
    return named.length > 2 ? `${named.slice(0, 2).join(' or ')} or other` : named.join(' or ');
  }
  if (schema.enum?.length) return schema.enum.map((v) => `"${v ?? 'null'}"`).join(' · ');
  const kinds = (Array.isArray(schema.type) ? schema.type : [schema.type]).filter(
    (t): t is string => typeof t === 'string',
  );
  const nullable = kinds.includes('null') || schema.nullable;
  const base = kinds.filter((t) => t !== 'null').join(' or ') || 'any';
  const inner = schema.items ? typeName(schema.items) : schema.additionalProperties
    ? typeName(typeof schema.additionalProperties === 'object' ? schema.additionalProperties : undefined) || 'any'
    : '';
  const said = base === 'array' ? `array of ${inner || 'objects'}` : base === 'object' && inner ? `object of ${inner}` : base;
  const withFormat = schema.format && base !== 'object' && base !== 'array' ? `${said} (${schema.format})` : said;
  return nullable ? `${withFormat} or null` : withFormat;
}

/** How a call is paid for, in the words the dashboard uses elsewhere. */
export function authList(security?: Record<string, string[]>[]): string[] {
  if (!security?.length) return ['No sign-in needed'];
  return security.map((scheme) => {
    const [name, scopes] = Object.entries(scheme)[0] ?? ['unknown', []];
    if (name === 'session') return 'Signed in';
    if (name === 'device') return 'Device key';
    if (name === 'agent') return 'Cloud agent key';
    if (name === 'wakatime') return 'WakaTime key';
    return scopes.length ? `OAuth ${scopes.join(' ')}` : 'OAuth';
  });
}

export type Field = { name: string; type: string; required: boolean; note: string };
/** A parameter also says where it travels: path, query or header. */
export type Param = Field & { where: string };
export type Entry = {
  key: string;
  method: string;
  path: string;
  id: string;
  tag: string;
  said: Run[][];
  params: Param[];
  body: string;
  bodyRequired: boolean;
  responses: { status: string; type: string; note: string }[];
  auth: string[];
  /** Schema names worth opening here, so the page links a call to the shapes it trades in. */
  types: string[];
};
export type Group = { tag: string; title: string; blurb: string; entries: Entry[] };

const TAGS: Record<string, { title: string; blurb: string }> = {
  account: {
    title: 'Your account',
    blurb: 'Signing in, your profile, your exports and deleting everything.',
  },
  compat: {
    title: 'WakaTime compatibility',
    blurb:
      'The URLs an editor plugin posts heartbeats to and reads its own totals from, with the same key. Paths, branches and cursors are dropped before anything is stored.',
  },
  developers: {
    title: 'Developer apps',
    blurb:
      'Registering a program, and the webhooks it may ask Tandem to call when a member’s counted time changes.',
  },
  devices: {
    title: 'Devices',
    blurb: 'Pairing a recorder, listing what reports for you and revoking it.',
  },
  evidence: {
    title: 'Evidence',
    blurb: 'Why a figure counted, and what a program may ask to see beyond it.',
  },
  hours: {
    title: 'Hours',
    blurb: 'The counted figure per project or in total, daily totals, and the breakdown by editor and language.',
  },
  review: {
    title: 'Review',
    blurb: 'Programs, the projects sent to them and the answers people give. For signed-in people only: no app or computer can call these.',
  },
  leaderboard: { title: 'Leaderboard', blurb: 'Opt-in ranking among members who joined it.' },
  research: { title: 'Research help', blurb: 'Optional answers about made-up examples. Nothing here reads anyone’s activity.' },
  measurements: {
    title: 'Measurements',
    blurb: 'Pinned figures: a program keeps the number it read, and later data cannot change it.',
  },
  oauth: { title: 'OAuth', blurb: 'Authorization code with PKCE, tokens, grants and revocation.' },
  ops: {
    title: 'Operations',
    blurb:
      'The machine’s own health, for the handles this Tandem names at start-up: arrivals, reconciliation, source coverage, the research program and its pause. Counts, versions and digests only, never a member’s rows, and no release authority.',
  },
  projects: { title: 'Projects', blurb: 'Creating, renaming, archiving and linking a repository.' },
  public: { title: 'Public pages', blurb: 'What anyone can read about a member who shares their total.' },
};

/** Every operation, grouped by tag in the order the document lists them, then by path and method. */
export function groups(doc: Doc): Group[] {
  const out: Group[] = [];
  for (const [path, operations] of Object.entries(doc.paths ?? {})) {
    for (const method of METHODS) {
      const operation = operations[method];
      if (!operation) continue;
      const tag = operation.tags?.[0] ?? 'other';
      let group = out.find((g) => g.tag === tag);
      if (!group) {
        const known = TAGS[tag];
        group = { tag, title: known?.title ?? tag, blurb: known?.blurb ?? '', entries: [] };
        out.push(group);
      }
      const json = operation.requestBody?.content?.['application/json']?.schema;
      const responses = Object.entries(operation.responses ?? {}).map(([status, response]) => ({
        status,
        type: typeName(response.content?.['application/json']?.schema),
        note: response.description ?? '',
      }));
      const body = refName(json);
      const types = [
        body,
        ...responses.map((r) => r.type.replace(/^array of /, '')),
        ...(operation.parameters ?? []).map((p) => refName(p.schema)),
      ].filter((name) => name && doc.components?.schemas?.[name]);
      group.entries.push({
        key: `${method} ${path}`,
        method,
        path,
        id: operation.operationId ?? `${method}-${path}`,
        tag,
        said: lines([operation.summary, operation.description].filter(Boolean).join('\n')),
        params: (operation.parameters ?? []).map((p) => ({
          name: p.name,
          where: p.in,
          type: typeName(p.schema),
          required: p.required === true,
          note: p.description ?? '',
        })),
        body,
        bodyRequired: operation.requestBody?.required === true,
        responses,
        auth: authList(operation.security),
        types: [...new Set(types)],
      });
    }
  }
  for (const group of out) {
    group.entries.sort((a, b) => a.path.localeCompare(b.path) || a.method.localeCompare(b.method));
  }
  return out;
}

/** A property list for one schema name, required fields first only in the sense that they are marked. */
export function fields(doc: Doc, name: string): Field[] {
  const schema = doc.components?.schemas?.[name];
  const required = new Set(schema?.required ?? []);
  return Object.entries(schema?.properties ?? {}).map(([key, value]) => ({
    name: key,
    type: typeName(value),
    required: required.has(key),
    note: value.description ?? '',
  }));
}

/** Case- and spacing-insensitive: what a person types has to match a path, a route or a sentence about it. */
export function matches(entry: Entry, query: string): boolean {
  const needle = query.trim().toLowerCase();
  if (!needle) return true;
  const haystack = [entry.path, entry.method, entry.id, entry.tag, entry.body, ...entry.types, ...entry.auth]
    .concat(entry.said.flat().map((run) => run.text))
    .join(' ')
    .toLowerCase();
  return needle.split(/\s+/).every((word) => haystack.includes(word));
}

/** Where a route belongs in the page, so `/api/v1/projects/{id}/time` sits with projects, not with `/api/v1/ping`. */
export function anchor(tag: string): string {
  return `tag-${tag.replace(/[^a-z0-9]+/gi, '-')}`;
}
