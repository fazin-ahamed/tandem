<!-- SPDX-License-Identifier: AGPL-3.0-only
     Settings, one section at a time, so each reads only what it shows. -->
<script lang="ts">
  import Avatar from '#lib/components/Avatar.svelte';
  import LookPicker from '#lib/components/LookPicker.svelte';
  import DevicesSettings from '#lib/components/DevicesSettings.svelte';
  import SharedLearning from '#lib/components/SharedLearning.svelte';
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { createInfiniteQuery, createMutation, createQuery, useQueryClient } from '@tanstack/svelte-query';
  import { api, unwrap, type Schemas } from '#lib/api/client.ts';
  import { readLabel } from '#lib/access.ts';
  import { extraLabel, purposeLabel, requestBadge, requestLine } from '#lib/evidence.ts';
  import { hackClubError, verificationLabel } from '#lib/hackclub.ts';
  import { when } from '#lib/format.ts';
  import { needsRecentSignIn, signInAgain } from '#lib/recent.ts';
  import { signedIn } from '#lib/signedin.ts';
  import { keys, me as meQuery, methods as methodsQuery, projects as projectsQuery } from '#lib/queries.ts';
  import Copy from '#lib/ui/Copy.svelte';
  import ResearchHelp from '#lib/components/ResearchHelp.svelte';
  import { preferences } from '#lib/research.ts';
  import Dialog from '#lib/ui/Dialog.svelte';
  import Problem from '#lib/ui/Problem.svelte';
  import Skeleton from '#lib/ui/Skeleton.svelte';
  import Switch from '#lib/ui/Switch.svelte';
  import { toast } from '#lib/ui/toast.svelte.ts';

  const approvalExpiry = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' });
  const SECTIONS = [
    ['profile', 'Profile'],
    ['look', 'Look'],
    ['devices', 'Devices & tools'],
    ['privacy', 'Privacy & data'],
    ['learning', 'Learning'],
    ['apps', 'Connected apps'],
    ['developer', 'Developer'],
  ] as const;
  // Links made before the sections existed pointed at anchors on one long page.
  const MOVED: Record<string, string> = {
    '#account': '/settings',
    '#hackclub': '/settings',
    '#editors': '/settings?section=devices',
    '#devices': '/settings?section=devices',
    '#sources': '/settings?section=devices',
    '#apps': '/settings?section=apps',
    '#evidence': '/settings?section=privacy',
    '#access': '/settings?section=privacy',
    '#data': '/settings?section=privacy',
  };
  const section = $derived(
    page.url.searchParams.get('delete') === '1'
      ? 'privacy'
      : (SECTIONS.find(([key]) => key === page.url.searchParams.get('section'))?.[0] ?? 'profile'),
  );
  $effect(() => {
    const to = MOVED[page.url.hash];
    if (to) goto(to, { replaceState: true });
  });

  const client = useQueryClient();
  const member = createQuery(meQuery);
  const methods = createQuery(methodsQuery);
  const grants = createQuery(() => ({ queryKey: keys.grants, enabled: section === 'apps', queryFn: () => unwrap(api.GET('/api/v1/grants')) }));
  const reads = createInfiniteQuery(() => ({
    queryKey: keys.accessLog,
    enabled: section === 'privacy',
    queryFn: ({ pageParam }) => unwrap(api.GET('/api/v1/access-log', { params: { query: { before: pageParam } } })),
    initialPageParam: undefined as number | undefined,
    getNextPageParam: (last) => last.next ?? undefined,
  }));
  const pendingFor = $derived(page.url.searchParams.get('pending_for') || undefined);
  const requests = createInfiniteQuery(() => ({
    queryKey: [...keys.evidenceRequests, pendingFor],
    enabled: section === 'privacy',
    queryFn: ({ pageParam }) =>
      unwrap(api.GET('/api/v1/evidence-requests', { params: { query: { before: pageParam, pending_for: pendingFor } } })),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (last) => last.next ?? undefined,
  }));
  const requestProjects = createQuery(() => ({
    ...projectsQuery(),
    enabled: !!requests.data?.pages.some(page => page.requests.length > 0),
  }));

  const research = createQuery(() => ({ ...preferences(), enabled: section === 'privacy' }));
  let helping = $state(false);
  const stopHelping = createMutation(() => ({
    mutationFn: () => unwrap(api.PUT('/api/v1/me/research-preferences', { body: { participating: false } })),
    onSuccess: () => {
      client.invalidateQueries({ queryKey: keys.research });
      toast('Stopped. Nothing more will be accepted from you.');
    },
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
      goto('/settings?section=privacy', { replaceState: true });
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
      client.invalidateQueries({ queryKey: keys.grants });
      client.invalidateQueries({ queryKey: keys.accessLog });
      toast(decision === 'approve' ? 'Approved for up to a week. Only the requested access was granted.' : 'Declined. Your hours are unchanged. Earlier copies remain with the app.');
    },
  }));

  let deleting = $state(false);
  let confirm = $state('');
  const remove = createMutation(() => ({
    mutationFn: () => unwrap(api.DELETE('/api/v1/account', { body: { confirm } })),
    onSuccess: () => {
      client.clear();
      signedIn(false);
      goto('/login', { replaceState: true });
    },
  }));
  const signOut = createMutation(() => ({
    mutationFn: () => unwrap(api.POST('/api/v1/auth/logout')),
    onSuccess: () => {
      client.clear();
      signedIn(false);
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
    <button type="button" class="pill pill--small" onclick={() => signOut.mutate()} disabled={signOut.isPending}>Sign out</button>
  </div>
  <Problem error={signOut.error} />
  <Problem error={member.error} />
  <nav class="tab-row" aria-label="Settings sections">
    {#each SECTIONS as [key, name] (key)}
      <a href={key === 'profile' ? '/settings' : `/settings?section=${key}`} aria-current={section === key ? 'page' : undefined} data-sveltekit-reset="false">{name}</a>
    {/each}
  </nav>

  {#if section === 'profile'}
  <section class="card panel" id="account" aria-labelledby="account-title">
    <h2 id="account-title">Profile</h2>
    {#if member.data}
      <div class="person">
        <Avatar name={member.data.display_name} url={member.data.avatar_url} size={44} me />
        <div><strong>{member.data.display_name}</strong><small>{member.data.hackclub ? 'Name and picture come from your Slack profile.' : `@${member.data.handle}`}</small></div>
      </div>
      <form
        class="inline-form"
        onsubmit={(event) => {
          event.preventDefault();
          changeHandle.mutate();
        }}
      >
        <label class="field">Handle<input class="input" value={newHandle()} oninput={(event) => (handleDraft = event.currentTarget.value)} required minlength="3" maxlength="32" pattern="[a-z0-9][a-z0-9\-]*[a-z0-9]" autocomplete="off" spellcheck="false" /></label>
        <button class="pill" type="submit" disabled={changeHandle.isPending || newHandle() === member.data.handle}>Change handle</button>
      </form>
      <p class="text-muted">Lowercase letters, digits and hyphens. Your old handle stops working at once and isn’t kept anywhere.</p>
      <Problem error={changeHandle.error} />
      <p><a href="/settings?section=privacy">Choose what others can see</a></p>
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

  {:else if section === 'look'}
  <LookPicker />
  <p class="rule">Kept in this browser.</p>

  {:else if section === 'devices'}
  <DevicesSettings />

  {:else if section === 'apps'}
  <section class="card panel" id="apps" aria-labelledby="apps-title">
    <h2 id="apps-title">Apps with access</h2>
    <p>Programs read your hours only after you allow them, and only what you allowed.</p>
    <Problem error={revokeGrant.error ?? grants.error} />
    {#if grants.data}
      <ul class="rows">
        {#each grants.data as grant (grant.id)}
          <li>
            <span><b>{grant.app_name}</b><small>{grant.scopes.join(', ')} · {grant.project_ids ? `${grant.project_ids.length} ${grant.project_ids.length === 1 ? 'project' : 'projects'}` : 'all projects'} · last read {when(grant.last_used_at)}</small></span>
            <span class="actions">
              {#if grant.pending_requests > 0}
                <a class="pill pill--small" href={`/settings?section=privacy&pending_for=${grant.id}#pending-requests`}>Requests ({grant.pending_requests})</a>
              {/if}
              <button type="button" class="pill pill--small pill--danger" disabled={revokeGrant.isPending} onclick={() => revokeGrant.mutate(grant.id)}>Revoke</button></span>
          </li>
        {:else}
          <li><span>No app can read your data.</span></li>
        {/each}
      </ul>
    {:else if !grants.error}
      <Skeleton height="3rem" />
    {/if}
  </section>

  {:else if section === 'learning'}
    <SharedLearning />

  {:else if section === 'privacy'}
  <section class="card panel" id="visibility" aria-labelledby="visibility-title">
    <h2 id="visibility-title">What others can see</h2>
    {#if member.data}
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

  <section class="card panel" id="research" aria-labelledby="research-title">
    <h2 id="research-title">Help improve Tandem</h2>
    <p>Optional. You say what you’d count in made-up situations. Nothing from your own work is read or sent, and it never changes your hours or rewards.</p>
    <Problem error={research.error ?? stopHelping.error} />
    {#if research.data}
      <p>{research.data.participating ? 'You’re taking part.' : 'You’re not taking part.'}{research.data.answered.length ? ` Examples answered: ${research.data.answered.length}.` : ''}</p>
      <div class="actions" style="justify-content: flex-start">
        <button type="button" class="pill" onclick={() => (helping = true)}>{research.data.participating ? 'Answer examples' : 'See how I can help'}</button>
        {#if research.data.participating}
          <button type="button" class="pill" disabled={stopHelping.isPending} onclick={() => stopHelping.mutate()}>Stop taking part</button>
        {/if}
      </div>
    {:else if !research.error}
      <Skeleton height="3rem" />
    {/if}
  </section>
  {#if helping}<ResearchHelp bind:open={helping} />{/if}

  <section class="card panel" id="evidence" aria-labelledby="evidence-title">
    <h2 id="evidence-title">Evidence requests</h2>
    {#if pendingFor}<p id="pending-requests">Awaiting your decision for this connection. <a href="/settings?section=privacy">Show all requests</a></p>{/if}
    <p>An app can request a pinned figure and its status, a breakdown of what counted, and a small sample of time intervals. Extra details need your approval and expire at the time shown. Check your access log below to see when the app accessed evidence.</p>
    <Problem error={requests.error ?? answer.error} retry={() => requests.refetch()} />
    {#if requests.data}
      <ul class="rows">
        {#each requests.data.pages.flatMap((page) => page.requests) as request (request.id)}
          {@const badge = requestBadge(request)}
          {@const project = requestProjects.data?.find(p => p.id === request.project_id)?.name ?? request.project_id}
          <li>
            <span>
              {#if request.status === 'awaiting_owner' && request.interval_from_ms != null && request.interval_to_ms != null}
                <b>May {request.app_name ?? 'this app'} see the intervals for {project} from {approvalExpiry.format(request.interval_from_ms)} to {approvalExpiry.format(request.interval_to_ms)}?</b>
                <small>Local time · {approvalExpiry.resolvedOptions().timeZone}. Only this window, for up to seven days.</small>
              {:else}
                <b>{request.app_name ?? 'An app'} · {project}</b>
              {/if}
              <small>{purposeLabel(request.purpose)} · {requestLine(request)}</small>
              {#if request.interval_from_ms != null && request.interval_to_ms != null}
                <small>Only intervals from {new Date(request.interval_from_ms).toISOString()} until {new Date(request.interval_to_ms).toISOString()} (end excluded). No sample from the rest of the claim. Declining leaves your hours unchanged.</small>
              {/if}
              {#if request.status === 'awaiting_owner' && request.interval_from_ms == null && request.required_direct_ms == null}<small>Approving opens {extraLabel(request.extra)}.</small>
              {:else if badge.showsExpiry && request.approved_until}<small>Until {approvalExpiry.format(new Date(request.approved_until))}.</small>{/if}
              <small>{badge.hint}</small>
              <small>{request.summary.policy_id} · {request.summary.revision}</small>
              <small>Pinned period from {request.summary.from} until {request.summary.to} (end excluded)</small>
              <small>Asked {when(request.created_at)}{request.extra.includes('devices') ? ' · Device reports reflect what is still available when the app reads them.' : ''}</small>
            </span>
            <span class="actions">
              <span class="badge {badge.tone}">{badge.label}</span>
              {#if request.status === 'awaiting_owner'}
                <button type="button" class="pill pill--small" disabled={answer.isPending} onclick={() => answer.mutate({ id: request.id, decision: 'deny' })}>Deny</button>
                <button type="button" class="pill pill--small pill--primary" disabled={answer.isPending} onclick={() => answer.mutate({ id: request.id, decision: 'approve' })}>{request.required_direct_ms != null ? 'Share only the answer' : 'Approve for a week'}</button>
              {/if}
            </span>
          </li>
        {:else}
          <li><span>{pendingFor ? 'No requests awaiting your decision for this connection.' : 'No app has asked you for evidence.'}</span></li>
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
    {#if needsRecentSignIn(download.error)}{@render signAgain('/settings?section=privacy')}{:else}<Problem error={download.error} />{/if}
  </section>
  {:else}
  <section class="card panel" aria-labelledby="developer-title">
    <h2 id="developer-title">Developer</h2>
    <ul class="rows">
      <li><span><b><a href="/developers">Developer apps</a></b><small>Register a program that reads hours with its owner’s permission.</small></span></li>
      <li><span><b><a href="/docs">API</a></b><small>Every route, and what each one needs.</small></span></li>
      {#if member.data?.operator}<li><span><b><a href="/ops">Operations</a></b><small>How the server is doing. Only operators see this.</small></span></li>{/if}
    </ul>
  </section>
  {/if}
</main>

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
