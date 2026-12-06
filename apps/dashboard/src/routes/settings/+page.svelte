<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { createInfiniteQuery, createMutation, createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { api, unwrap, type Schemas } from '#lib/api/client.ts';
  import { readLabel } from '#lib/access.ts';
  import { extraLabel, purposeLabel, requestBadge, requestLine } from '#lib/evidence.ts';
  import { hackClubError, verificationLabel } from '#lib/hackclub.ts';
  import { sourceLines, statusBadge } from '#lib/integrations.ts';
  import { monthDay, sourceName, when } from '#lib/format.ts';
  import { needsRecentSignIn, signInAgain } from '#lib/recent.ts';
  import { keys, me as meQuery, methods as methodsQuery } from '#lib/queries.ts';
  import Copy from '#lib/ui/Copy.svelte';
  import Dialog from '#lib/ui/Dialog.svelte';
  import Problem from '#lib/ui/Problem.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';
  import Switch from '#lib/ui/Switch.svelte';
  import { toast } from '#lib/ui/toast.svelte.ts';

  const client = useQueryClient();
  const member = createQuery(meQuery);
  const devices = createQuery(() => ({ queryKey: keys.devices, queryFn: () => unwrap(api.GET('/api/v1/devices')) }));
  const grants = createQuery(() => ({ queryKey: keys.grants, queryFn: () => unwrap(api.GET('/api/v1/grants')) }));
  const methods = createQuery(methodsQuery);
  const health = createQuery(() => ({ queryKey: keys.integrations, queryFn: () => unwrap(api.GET('/api/v1/integrations')) }));
  const reads = createInfiniteQuery(() => ({
    queryKey: keys.accessLog,
    queryFn: ({ pageParam }) => unwrap(api.GET('/api/v1/access-log', { params: { query: { before: pageParam } } })),
    initialPageParam: undefined as number | undefined,
    getNextPageParam: (last) => last.next ?? undefined,
  }));
  const requests = createInfiniteQuery(() => ({
    queryKey: keys.evidenceRequests,
    queryFn: ({ pageParam }) =>
      unwrap(api.GET('/api/v1/evidence-requests', { params: { query: { before: pageParam } } })),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (last) => last.next ?? undefined,
  }));

  // Back from connecting Hack Club: say so once, then drop the parameter.
  $effect(() => {
    if (page.url.searchParams.get('hackclub') === 'connected') {
      toast('Connected to Hack Club');
      goto('/settings', { replaceState: true });
    }
  });
  const linkFailure = $derived(hackClubError(page.url.searchParams.get('error')));

  // Back from signing in again to delete: open the dialog once, then drop the parameter.
  $effect(() => {
    if (page.url.searchParams.get('delete') === '1') {
      deleting = true;
      goto('/settings', { replaceState: true });
    }
  });

  const profile = createMutation(() => ({
    mutationFn: (body: Schemas['ProfileSettings']) => unwrap(api.PATCH('/api/v1/me', { body })),
    onSuccess: () => {
      client.invalidateQueries({ queryKey: keys.me });
      toast('Saved');
    },
  }));
  const board = createMutation(() => ({
    mutationFn: (joined: boolean) => unwrap(api.PUT('/api/v1/me/leaderboard', { body: { joined } })),
    onSuccess: () => {
      client.invalidateQueries({ queryKey: keys.me });
      client.invalidateQueries({ queryKey: keys.leaderboard });
      toast('Saved');
    },
  }));
  const change = (patch: Partial<Schemas['ProfileSettings']>) =>
    profile.mutate({ public: member.data?.public ?? true, share_total: member.data?.share_total ?? false, ...patch });

  let handleDraft = $state<string | undefined>();
  const newHandle = () => (handleDraft ?? member.data?.handle ?? '').trim();
  const changeHandle = createMutation(() => ({
    mutationFn: () => unwrap(api.PUT('/api/v1/me/handle', { body: { handle: newHandle() } })),
    onSuccess: () => {
      handleDraft = undefined;
      client.invalidateQueries({ queryKey: keys.me });
      toast('Handle changed');
    },
  }));

  const unlink = createMutation(() => ({
    mutationFn: () => unwrap(api.DELETE('/api/v1/auth/hackclub')),
    onSuccess: () => {
      client.invalidateQueries({ queryKey: keys.me });
      toast('Hack Club disconnected');
    },
  }));

  let editorLabel = $state('My editors');
  const editorKey = createMutation(() => ({
    mutationFn: () => unwrap(api.POST('/api/v1/devices/wakatime-keys', { body: { label: editorLabel } })),
    onSuccess: () => client.invalidateQueries({ queryKey: keys.devices }),
  }));
  const config = $derived(
    editorKey.data ? `[settings]\napi_url = ${editorKey.data.api_url}\napi_key = ${editorKey.data.api_key}\n` : '',
  );

  let deviceLabel = $state('Laptop');
  const pairing = createMutation(() => ({
    mutationFn: () => unwrap(api.POST('/api/v1/devices/pairing-codes', { body: { label: deviceLabel } })),
  }));

  let removing = $state<Schemas['Device'] | null>(null);
  const revokeDevice = createMutation(() => ({
    mutationFn: (id: string) => unwrap(api.DELETE('/api/v1/devices/{id}', { params: { path: { id } } })),
    onSuccess: () => {
      removing = null;
      client.invalidateQueries({ queryKey: keys.devices });
      toast('Device removed. Its key stops working now.');
    },
  }));
  const revokeGrant = createMutation(() => ({
    mutationFn: (id: string) => unwrap(api.DELETE('/api/v1/grants/{id}', { params: { path: { id } } })),
    onSuccess: () => {
      client.invalidateQueries({ queryKey: keys.grants });
      toast('Access revoked. The app can’t read anything now.');
    },
  }));
  const answer = createMutation(() => ({
    mutationFn: ({ id, decision }: { id: string; decision: 'approve' | 'deny' }) =>
      unwrap(api.POST('/api/v1/evidence-requests/{id}/decision', { params: { path: { id } }, body: { decision } })),
    onSuccess: (_data, { decision }) => {
      client.invalidateQueries({ queryKey: keys.evidenceRequests });
      client.invalidateQueries({ queryKey: keys.accessLog });
      toast(decision === 'approve' ? 'Approved for a week. The app can read that evidence until then.' : 'Denied. The app keeps only the figure it pinned.');
    },
  }));

  let deleting = $state(false);
  let confirm = $state('');
  const remove = createMutation(() => ({
    mutationFn: () => unwrap(api.DELETE('/api/v1/account', { body: { confirm } })),
    onSuccess: () => {
      client.clear();
      goto('/login', { replaceState: true });
    },
  }));
  const download = createMutation(() => ({
    mutationFn: async () => {
      const file = await unwrap(api.GET('/api/v1/export', { parseAs: 'blob' }));
      const url = URL.createObjectURL(file);
      Object.assign(document.createElement('a'), { href: url, download: 'tandem-export.json' }).click();
      URL.revokeObjectURL(url);
    },
  }));
  const signOut = createMutation(() => ({
    mutationFn: () => unwrap(api.POST('/api/v1/auth/logout')),
    onSuccess: () => {
      client.clear();
      goto('/login', { replaceState: true });
    },
  }));
</script>

<svelte:head><title>Settings · Tandem</title></svelte:head>

{#snippet signAgain(next: string)}
  <div class="notice" role="alert">
    <p>For your safety, sign in again first. This needs a sign-in from the last 10 minutes.</p>
    <a class="pill pill--small" href={signInAgain(next)}>Sign in again with Hack Club</a>
  </div>
{/snippet}

<main class="page" id="main" tabindex="-1">
  <div class="title-row">
    <h1>Settings</h1>
    <button type="button" class="pill" onclick={() => signOut.mutate()} disabled={signOut.isPending}>Sign out</button>
  </div>
  <Problem error={member.error ?? signOut.error} />
  <nav class="range-tabs section-nav" aria-label="Settings sections">
    <a class="range-tab" href="#account">Profile</a>
    <a class="range-tab" href="#editors">Setup</a>
    <a class="range-tab" href="#apps">Apps</a>
    <a class="range-tab" href="#evidence">Evidence</a>
    <a class="range-tab" href="#data">Your data</a>
  </nav>

  <section class="card panel" id="account" aria-labelledby="account-title">
    <h2 id="account-title">Profile</h2>
    {#if member.data}
      <p>You show up as <strong>{member.data.display_name}</strong>. Your handle, used in links, is <strong>{member.data.handle}</strong>.</p>
      {#if member.data.hackclub}<p class="text-muted">The name comes from your Slack profile and is read again each time you sign in with Hack Club.</p>{/if}
      <form
        class="inline-form"
        onsubmit={(event) => {
          event.preventDefault();
          changeHandle.mutate();
        }}
      >
        <label class="field">New handle<input class="input" value={newHandle()} oninput={(event) => (handleDraft = event.currentTarget.value)} required minlength="3" maxlength="32" pattern="[a-z0-9][a-z0-9\-]*[a-z0-9]" autocomplete="off" spellcheck="false" /></label>
        <button class="pill" type="submit" disabled={changeHandle.isPending || newHandle() === member.data.handle}>Change handle</button>
      </form>
      <p class="text-muted">Lowercase letters, digits and hyphens. Your old handle stops working at once and isn’t kept anywhere.</p>
      <Problem error={changeHandle.error} />
      <Switch label="Public profile" hint="Shows your name and the projects you mark public." checked={member.data.public ?? true} disabled={profile.isPending} onchange={(value) => change({ public: value })} />
      <Switch label="Show total hours" hint="Whole hours over the last year, up to yesterday. Never dates or live activity." checked={member.data.share_total ?? false} disabled={profile.isPending || !member.data.public} onchange={(value) => change({ share_total: value })} />
      <Switch label="Leaderboard" hint="Ranks your counted hours against other members who joined, for fun. Off until you turn it on. Turning it off removes you at once." checked={member.data.leaderboard ?? false} disabled={board.isPending} onchange={(value) => board.mutate(value)} />
      {#if member.data.public}<p><a href="/u/{member.data.handle}">See your public profile</a></p>{/if}
      <Problem error={profile.error} />
      <Problem error={board.error} />
    {:else}
      <Skeleton height="6rem" />
    {/if}
  </section>

  {#if methods.data?.hackclub || member.data?.hackclub}
    <section class="card panel" id="hackclub" aria-labelledby="hackclub-title">
      <h2 id="hackclub-title">Hack Club</h2>
      <Problem error={linkFailure} />
      {#if member.data?.hackclub}
        <p>Connected. You can sign in with your Hack Club account. Verification: <strong>{verificationLabel(member.data.hackclub.verification_status)}</strong></p>
        <p>Disconnecting keeps this account and its hours. Signing in with Hack Club again would start a new account, so to return to this one you’d need a recovery code from the Tandem team.</p>
        <div class="actions" style="justify-content: flex-start">
          <button type="button" class="pill pill--danger" disabled={unlink.isPending} onclick={() => unlink.mutate()}>Disconnect Hack Club</button>
        </div>
        {#if needsRecentSignIn(unlink.error)}{@render signAgain('/settings#hackclub')}{:else}<Problem error={unlink.error} />{/if}
      {:else}
        <p>Connect your Hack Club account to sign in with it. Tandem keeps the account’s ID and its verification status.</p>
        <div class="actions" style="justify-content: flex-start">
          <a class="pill" href="/api/v1/auth/hackclub/start?link=true">Connect Hack Club</a>
        </div>
      {/if}
    </section>
  {/if}

  <section class="card panel" id="editors" aria-labelledby="editors-title">
    <h2 id="editors-title">Connect your editors</h2>
    <p>Any editor with a WakaTime plugin can report to Tandem, set up the way Hackatime is. Only project names, languages and times are kept; file paths and branches are dropped before storing.</p>
    <form
      class="inline-form"
      onsubmit={(event) => {
        event.preventDefault();
        editorKey.mutate();
      }}
    >
      <label class="field">Key name<input class="input" bind:value={editorLabel} required maxlength="80" /></label>
      <button class="pill pill--primary" type="submit" disabled={editorKey.isPending}>Create key</button>
    </form>
    <Problem error={editorKey.error} />
    {#if config}
      <ol class="list-decimal space-y-2 pl-5">
        <li>Save this as <span class="code">~/.wakatime.cfg</span>. It replaces any Hackatime or WakaTime settings there, so keep a copy if you use them.
          <div class="mt-2"><Copy label="editor settings" text={config} /></div></li>
        <li>Install the WakaTime plugin in your editor and restart it.</li>
        <li>Work for a few minutes. Your project appears on <a href="/">My week</a>.</li>
      </ol>
      <p class="notice">This key is shown once. Create a new one if you lose it.</p>
    {/if}
  </section>

  <section class="card panel" id="devices" aria-labelledby="devices-title">
    <h2 id="devices-title">Devices and keys</h2>
    <p>The Tandem recorder follows your editors and coding agents, and sends times and project names, never code, prompts or file paths.</p>
    <div class="actions" style="justify-content: flex-start"><a class="pill pill--primary" href="/setup">Add this computer</a></div>
    <p>On a computer without a browser, such as one you reach over SSH, install the recorder there, make a pairing code below and run the command it shows.</p>
    <form
      class="inline-form"
      onsubmit={(event) => {
        event.preventDefault();
        pairing.mutate();
      }}
    >
      <label class="field">Device name<input class="input" bind:value={deviceLabel} required maxlength="80" /></label>
      <button class="pill" type="submit" disabled={pairing.isPending}>Get pairing code</button>
    </form>
    <Problem error={pairing.error} />
    {#if pairing.data}
      <Copy label="pairing command" text={`tandem pair ${pairing.data.code} --server ${location.origin}`} />
      <p>Run this on that computer, the one without a browser. The code works once, within 10 minutes. Other clients can exchange it at <span class="code">POST /api/v1/devices/register</span>.</p>
    {/if}
    {#if devices.data}
      <ul class="rows">
        {#each devices.data as device (device.id)}
          <li>
            <span><b>{device.label}</b><small>{device.platform === 'wakatime' ? 'Editor key' : device.platform || 'Device'} · added {monthDay.format(new Date(device.created_at))} · last sent {when(device.last_seen_at)}</small></span>
            <span class="actions"><button type="button" class="pill pill--small pill--danger" onclick={() => (removing = device)}>Remove</button></span>
          </li>
        {:else}
          <li><span>No devices or keys yet.</span></li>
        {/each}
      </ul>
    {:else if devices.error}
      <Problem error={devices.error} />
    {:else}
      <Skeleton height="3rem" />
    {/if}
  </section>

  <section class="card panel" id="sources" aria-labelledby="sources-title">
    <h2 id="sources-title">Source health</h2>
    <p>What each device and source reported, not independent verification. Coverage is unknown when reports are missing, over 24 hours old, or conflicting.</p>
    <Problem error={health.error} retry={() => health.refetch()} />
    {#if health.data}
      <ul class="rows">
        {#each health.data as device (device.id)}
          <li>
            <span><b>{device.label}</b><small>{device.kind === 'editor_key' ? 'Editor key' : device.os ? `${device.os} computer` : 'Computer'} · {device.last_reported_at ? `last reported ${when(device.last_reported_at)}` : 'nothing reported yet'}</small></span>
          </li>
          {#each device.sources as source (source.source_id)}
            {@const badge = statusBadge(source.status)}
            <li>
              <span><b>{sourceName(source.source_id)}</b>{#each sourceLines(source) as line, i (i)}<small>{line}</small>{/each}<small>Last reported {when(source.last_reported_at)}</small></span>
              <span class="badge {badge.tone}">{badge.label}</span>
            </li>
          {/each}
        {:else}
          <li><span>Nothing has reported yet. Connect an editor or set up the recorder above.</span></li>
        {/each}
      </ul>
    {:else if !health.error}
      <Skeleton height="3rem" />
    {/if}
  </section>

  <section class="card panel" id="apps" aria-labelledby="apps-title">
    <h2 id="apps-title">Apps with access</h2>
    <p>Programs read your hours only after you allow them, and only what you allowed.</p>
    <Problem error={revokeGrant.error ?? grants.error} />
    {#if grants.data}
      <ul class="rows">
        {#each grants.data as grant (grant.id)}
          <li>
            <span><b>{grant.app_name}</b><small>{grant.scopes.join(', ')} · {grant.project_ids ? `${grant.project_ids.length} ${grant.project_ids.length === 1 ? 'project' : 'projects'}` : 'all projects'} · last read {when(grant.last_used_at)}</small></span>
            <span class="actions"><button type="button" class="pill pill--small pill--danger" disabled={revokeGrant.isPending} onclick={() => revokeGrant.mutate(grant.id)}>Revoke</button></span>
          </li>
        {:else}
          <li><span>No app can read your data.</span></li>
        {/each}
      </ul>
    {:else if !grants.error}
      <Skeleton height="3rem" />
    {/if}
  </section>

  <section class="card panel" id="evidence" aria-labelledby="evidence-title">
    <h2 id="evidence-title">Evidence requests</h2>
    <p>An app can ask to see the detail behind a figure it pinned of yours. By default it gets only that figure and its status. Approving opens what it listed, until the day shown, and every read it then makes appears in your access log below.</p>
    <Problem error={requests.error ?? answer.error} retry={() => requests.refetch()} />
    {#if requests.data}
      <ul class="rows">
        {#each requests.data.pages.flatMap((page) => page.requests) as request (request.id)}
          {@const badge = requestBadge(request.status)}
          <li>
            <span>
              <b>{request.app_name ?? 'An app'}</b>
              <small>{purposeLabel(request.purpose)} · {requestLine(request)}</small>
              {#if request.status === 'awaiting_owner'}<small>Approving opens {extraLabel(request.extra)}.</small>
              {:else if request.approved_until}<small>Until {monthDay.format(new Date(request.approved_until))}.</small>{/if}
              <small>Asked {when(request.created_at)} · pinned {monthDay.format(new Date(request.summary.from))}</small>
            </span>
            <span class="actions">
              <span class="badge {badge.tone}" title={badge.hint}>{badge.label}</span>
              {#if request.status === 'awaiting_owner'}
                <button type="button" class="pill pill--small" disabled={answer.isPending} onclick={() => answer.mutate({ id: request.id, decision: 'deny' })}>Deny</button>
                <button type="button" class="pill pill--small pill--primary" disabled={answer.isPending} onclick={() => answer.mutate({ id: request.id, decision: 'approve' })}>Approve for a week</button>
              {/if}
            </span>
          </li>
        {:else}
          <li><span>No app has asked you for evidence.</span></li>
        {/each}
      </ul>
      {#if requests.hasNextPage}
        <div class="actions" style="justify-content: flex-start">
          <button type="button" class="pill" disabled={requests.isFetchingNextPage} onclick={() => requests.fetchNextPage()}>Show older requests</button>
        </div>
      {/if}
    {:else if !requests.error}
      <Skeleton height="3rem" />
    {/if}
  </section>

  <section class="card panel" id="access" aria-labelledby="access-title">
    <h2 id="access-title">Access log</h2>
    <p>Every read by an app you allowed, newest first: which app, what it read and when. It names no content, and is kept for 90 days.</p>
    <Problem error={reads.error} retry={() => reads.refetch()} />
    {#if reads.data}
      <ul class="rows">
        {#each reads.data.pages.flatMap((page) => page.reads) as read (read.id)}
          <li>
            <span><b>{read.app_name ?? 'An app (name not kept)'}</b><small>{readLabel(read.action)}{read.project_name ? ` · ${read.project_name}` : ''}</small></span>
            <time datetime={read.at}>{when(read.at)}</time>
          </li>
        {:else}
          <li><span>No app has read your data.</span></li>
        {/each}
      </ul>
      {#if reads.hasNextPage}
        <div class="actions" style="justify-content: flex-start">
          <button type="button" class="pill" disabled={reads.isFetchingNextPage} onclick={() => reads.fetchNextPage()}>Show older reads</button>
        </div>
      {/if}
    {:else if !reads.error}
      <Skeleton height="3rem" />
    {/if}
  </section>

  <section class="card panel" id="data" aria-labelledby="data-title">
    <h2 id="data-title">Your data</h2>
    <p>Download everything Tandem holds about you, or delete your account and all of it.</p>
    <div class="actions" style="justify-content: flex-start">
      <button type="button" class="pill" disabled={download.isPending} onclick={() => download.mutate()}>Download my data</button>
      <button type="button" class="pill pill--danger" onclick={() => ((confirm = ''), remove.reset(), (deleting = true))}>Delete account</button>
    </div>
    {#if needsRecentSignIn(download.error)}{@render signAgain('/settings')}{:else}<Problem error={download.error} />{/if}
  </section>
</main>

<Dialog bind:open={() => removing !== null, (open) => !open && (removing = null)} title="Remove {removing?.label}?" description="Its key stops working at once. Time it already sent stays.">
  <Problem error={revokeDevice.error} />
  <div class="actions">
    <button type="button" class="pill" onclick={() => (removing = null)}>Keep it</button>
    <button type="button" class="pill pill--danger" disabled={revokeDevice.isPending} onclick={() => removing && revokeDevice.mutate(removing.id)}>Remove</button>
  </div>
</Dialog>

<Dialog bind:open={deleting} title="Delete your account" description="Your projects, activity, totals, saved figures and app access are removed at once. This can’t be undone.">
  <form
    class="stack-form"
    onsubmit={(event) => {
      event.preventDefault();
      remove.mutate();
    }}
  >
    <label class="field"><span>Type <span class="code">{member.data?.handle}</span> to confirm</span><input class="input" bind:value={confirm} autocomplete="off" spellcheck="false" /></label>
    {#if needsRecentSignIn(remove.error)}{@render signAgain('/settings?delete=1')}{:else}<Problem error={remove.error} />{/if}
    <div class="actions">
      <button type="button" class="pill" onclick={() => (deleting = false)}>Cancel</button>
      <button type="submit" class="pill pill--danger" disabled={confirm !== member.data?.handle || remove.isPending}>Delete everything</button>
    </div>
  </form>
</Dialog>
