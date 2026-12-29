<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  // The API reference, drawn from the document the server generates from its own routes. Nothing is injected as HTML:
  // each description is data rendered as text, so the strict content security policy needs no exception.
  import { createQuery } from '@tanstack/svelte-query';
  import { anchor, fields, groups, lines, matches, type Doc, type Entry } from '#lib/docs.ts';
  import { keys } from '#lib/queries.ts';
  import Copy from '#lib/ui/Copy.svelte';
  import Problem from '#lib/ui/Problem.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';

  async function load(): Promise<Doc> {
    const reply = await fetch('/api/v1/openapi.json');
    if (!reply.ok) throw new Error('The API document could not be read. Try again shortly.');
    return (await reply.json()) as Doc;
  }

  const read = createQuery(() => ({ queryKey: keys.docs, queryFn: load, staleTime: 300_000 }));
  let query = $state('');
  const sections = $derived.by(() => {
    const all = groups(read.data ?? {});
    if (!query.trim()) return all;
    return all
      .map((group) => ({ ...group, entries: group.entries.filter((entry) => matches(entry, query)) }))
      .filter((group) => group.entries.length);
  });
  const count = $derived(sections.reduce((sum, group) => sum + group.entries.length, 0));
  const known = $derived(new Set(Object.keys(read.data?.components?.schemas ?? {})));

  function type(name: string) {
    return known.has(name) ? fields(read.data ?? {}, name) : [];
  }

  // Each section's own anchor, so a link to #tag-hours opens the page with Hours in view.
  function id(entry: Entry): string {
    return `${entry.method}-${entry.path.replace(/[^a-z0-9]+/gi, '-')}`.toLowerCase();
  }
</script>

<svelte:head><title>API reference · Tandem</title></svelte:head>

<main class="page wide" id="main" tabindex="-1">
  <div class="title-row">
    <h1>API reference</h1>
    <a class="pill pill--small" href="/api/v1/openapi.json">OpenAPI document</a>
  </div>

  <section class="card panel">
    <h2>What do you want to do?</h2>
    <details>
      <summary>Track my own editor</summary>
      <p>In <a href="/setup">Setup</a>, choose your computer and create a personal editor key. Copy the two values into your editor’s WakaTime settings.</p>
      <pre class="code">[settings]
api_url = {location.origin}/api/compat/wakatime/v1
api_key = YOUR_EDITOR_KEY</pre>
      <p>Restart your editor, edit a tracked project, then check <a href="/settings?section=devices">Devices &amp; tools</a>. Keep the original settings to restore forwarding. This changes the destination of heartbeats. It cannot import a WakaTime account.</p>
    </details>
    <details>
      <summary>Read a member’s authorized figure for my program</summary>
      <p>Use a server-side OAuth token for the approved project. Verify the member’s identity and the policy first. With a TypeScript SDK client, read the UTC window, then pin that same revision.</p>
      <pre class="code">{`const from = '2026-12-01T00:00:00Z'
const to = '2026-12-08T00:00:00Z'
const live = await tandem.projects.time(projectId, { from, to })
if (live.provisional || live.total_milliseconds == null) {
  throw new Error('No final figure available')
}
const pin = await tandem.measurements.create({
  projectId, from, to, expectedRevision: live.revision,
  idempotencyKey: 'submission-' + submissionId,
})`}</pre>
      <p>Store the returned pin with the submission. A revision conflict needs a fresh read. A null value means unavailable. See the <a href="https://github.com/fazin-ahamed/tandem/blob/main/sdk/typescript/examples/organizer.mjs">organizer example</a> for identity, policy and scope checks.</p>
    </details>
    <p>Base URL <span class="code">{location.origin}/api/v1</span>. Ranges include the start and exclude the end. Use RFC 3339 UTC for dates. Compare exact milliseconds where available and round only for display. Errors use <span class="code">application/problem+json</span> with a stable <span class="code">code</span>.</p>
    <label class="field">
      Find a route
      <small>Matches a path, a word in its description, or the credential it needs.</small>
      <input class="input" type="search" bind:value={query} placeholder="measurements, time:read, wakatime" />
      {#if query.trim()}
        <small aria-live="polite">{count} {count === 1 ? 'route' : 'routes'} match.</small>
      {/if}
    </label>
    {#if sections.length}
      <nav class="doc-nav" aria-label="Sections">
        {#each sections as group (group.tag)}
          <a class="doc-link" href="#{anchor(group.tag)}">{group.title}</a>
        {/each}
      </nav>
    {/if}
  </section>

  <Problem error={read.error} retry={() => read.refetch()} />
  {#if !read.data && !read.error}
    {#each Array(4) as _, i (i)}<Skeleton height="7rem" index={i} />{/each}
  {:else if read.data && !sections.length}
    <section class="card panel"><p>No route matches “{query}”.</p></section>
  {/if}

  {#each sections as group (group.tag)}
    <section class="card panel" id={anchor(group.tag)}>
      <div class="card-head">
        <h2>{group.title}</h2>
        <span class="rule">{group.entries.length} {group.entries.length === 1 ? 'route' : 'routes'}</span>
      </div>
      {#if group.blurb}<p>{group.blurb}</p>{/if}
    </section>

    {#each group.entries as entry (entry.key)}
      <section class="card panel route" id={id(entry)}>
        <div class="route-head">
          <span class="method method--{entry.method}">{entry.method.toUpperCase()}</span>
          <span class="code route-path">{entry.path}</span>
          {#each entry.auth as scheme (scheme)}
            <span class="badge is-quiet">{scheme}</span>
          {/each}
        </div>

        {#if entry.said.length}
          <div class="prose">
            {#each entry.said as line, i (i)}
              <p>
                {#each line as run, j (j)}
                  {#if run.code}<span class="code">{run.text}</span>{:else}{run.text}{/if}
                {/each}
              </p>
            {/each}
          </div>
        {/if}

        {#if entry.params.length}
          <div class="doc-rows">
            <h3 class="doc-h">Parameters</h3>
            {#each entry.params as param (param.name + param.where)}
              <div class="doc-row">
                <span class="doc-name">{param.name}</span>
                <span class="doc-type">{param.type} <span class="doc-where">{param.where}</span></span>
                <span class="doc-note">
                  {param.required ? 'Required.' : 'Optional.'}
                  {#each lines(param.note) as line, i (i)}
                    {#each line as run, j (j)}
                      {#if run.code}<span class="code">{run.text}</span>{:else}{run.text}{/if}
                    {/each}
                  {/each}
                </span>
              </div>
            {/each}
          </div>
        {/if}

        {#if entry.body || entry.responses.length}
          <div class="doc-rows">
            <h3 class="doc-h">JSON</h3>
            {#if entry.body}
              <div class="doc-row">
                <span class="doc-name">body</span>
                <span class="doc-type">{entry.body}</span>
                <span class="doc-note">{entry.bodyRequired ? 'Required.' : 'Optional.'}</span>
              </div>
            {/if}
            {#each entry.responses as response (response.status)}
              <div class="doc-row">
                <span class="doc-name">{response.status}</span>
                <span class="doc-type">{response.type}</span>
                <span class="doc-note">{response.note}</span>
              </div>
            {/each}
          </div>
        {/if}

        {#if entry.types.length}
          {#each entry.types as name (name)}
            <details class="doc-type-block">
              <summary><span class="code">{name}</span> <span class="doc-where">fields</span></summary>
              <div class="doc-rows">
                {#each type(name) as field (field.name)}
                  <div class="doc-row">
                    <span class="doc-name">{field.name}</span>
                    <span class="doc-type">{field.type}</span>
                    <span class="doc-note">
                      {field.required ? 'Always present.' : 'May be absent.'}
                      {#each lines(field.note) as line, i (i)}
                        {#each line as run, j (j)}
                          {#if run.code}<span class="code">{run.text}</span>{:else}{run.text}{/if}
                        {/each}
                      {/each}
                    </span>
                  </div>
                {/each}
              </div>
            </details>
          {/each}
        {/if}
      </section>
    {/each}
  {/each}

  {#if read.data}
    <section class="card panel">
      <h2>Signing a program in</h2>
      <p>
        Programs use the authorization code flow with PKCE: send the member to the address below, then exchange the
        code. Tandem stores no client secrets of its own beyond what you set here, and a token reads only the projects
        a member approved.
      </p>
      <Copy label="authorization address" text={`${location.origin}/oauth/authorize?client_id=…&redirect_uri=…&scope=time:read projects:read&state=…&code_challenge=…&code_challenge_method=S256`} />
      <p>
        Register the app at <a href="/developers">Developers</a>. Members choose what to share during authorization. The TypeScript SDK in
        <span class="code">sdk/typescript</span> is generated from this same document.
      </p>
    </section>
  {/if}
</main>

<style lang="css">
  pre.code { white-space: pre-wrap; overflow-wrap: anywhere; margin: .75rem 0; }
  .route { display: grid; gap: .8rem; }
  .route-head { display: flex; flex-wrap: wrap; align-items: center; gap: .4rem .6rem; }
  .route-path { font-weight: 600; overflow-wrap: anywhere; }
  .method {
    padding: .2rem .5rem;
    border-radius: 6px;
    font: 700 .72rem/1.4 var(--mono);
    letter-spacing: .04em;
    background: var(--shell);
    color: var(--ink);
  }
  .method--get { background: var(--mint); color: var(--mint-ink); }
  .method--post { background: light-dark(#ffe1ec, #4d2439); }
  .method--put, .method--patch { background: var(--sun); color: var(--sun-ink); }
  .method--delete { background: var(--coral); color: var(--coral-ink); }
  .prose { display: grid; gap: .4rem; }
  .prose p { max-width: 62rem; color: var(--muted); }
  .doc-h { font-size: .95rem; }
  .doc-rows { display: grid; gap: .35rem; }
  .doc-row {
    display: grid;
    grid-template-columns: minmax(0, 11rem) minmax(0, 12rem) minmax(0, 1fr);
    gap: .25rem .8rem;
    align-items: baseline;
    padding-block: .3rem;
    border-top: 1px solid var(--line);
  }
  .doc-name { font: 600 .92rem/1.4 var(--mono); overflow-wrap: anywhere; }
  .doc-type { font-size: .9rem; color: var(--muted); overflow-wrap: anywhere; }
  .doc-where { font-size: .85rem; color: var(--muted); }
  .doc-note { display: grid; gap: .2rem; font-size: .92rem; color: var(--muted); }
  .doc-type-block { border-top: 1px solid var(--line); padding-top: .4rem; }
  .doc-type-block summary { cursor: pointer; font-size: .92rem; }
  /* A schema name or a media type is one long word: it has to break rather than push the page sideways on a phone. */
  .doc-type-block summary, .doc-note, .prose p { overflow-wrap: anywhere; }
  .doc-type-block[open] summary { margin-block-end: .4rem; }
  .doc-nav { display: flex; flex-wrap: wrap; gap: .4rem; }
  .doc-link {
    padding: .35rem .7rem;
    border-radius: 8px;
    background: var(--shell);
    color: var(--ink);
    font-size: .92rem;
    text-decoration: none;
  }
  .doc-link:hover { background: var(--brand-soft); }
  @media (max-width: 46rem) {
    .doc-row { grid-template-columns: minmax(0, 1fr); gap: .1rem; }
  }
</style>
