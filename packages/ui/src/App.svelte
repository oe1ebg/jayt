<script lang="ts">
  import { untrack } from 'svelte';
  import { kindCss } from './bytemap.js';
  import type { Platform } from './platform.js';
  import type { Session, SessionState } from './session.js';
  import FileBar from './components/FileBar.svelte';
  import Overview from './components/Overview.svelte';
  import ChannelGrid from './components/ChannelGrid.svelte';
  import SettingsForm from './components/SettingsForm.svelte';
  import BytesView from './components/BytesView.svelte';
  import DiffView from './components/DiffView.svelte';
  import ExportImport from './components/ExportImport.svelte';
  import ConvertPanel from './components/ConvertPanel.svelte';
  import RadioPanel from './components/RadioPanel.svelte';
  import './app.css';

  interface Props {
    platform: Platform;
    session: Session;
  }
  let { platform, session }: Props = $props();

  let st: SessionState = $state.raw(untrack(() => session.state));
  $effect(() => session.subscribe((v) => (st = v)));

  type Tab = 'overview' | 'channels' | 'settings' | 'bytes' | 'diff' | 'export' | 'convert' | 'radio';
  interface TabDef {
    id: Tab;
    label: string;
    needsFile: boolean;
  }
  let tab: Tab = $state('overview');
  let dragging = $state(false);

  const tabs: TabDef[] = $derived([
    { id: 'overview', label: 'Overview', needsFile: true },
    { id: 'channels', label: 'Channels', needsFile: true },
    { id: 'settings', label: 'Settings', needsFile: true },
    { id: 'bytes', label: 'Bytes', needsFile: true },
    { id: 'diff', label: 'Compare', needsFile: true },
    { id: 'export', label: 'Export / import', needsFile: true },
    { id: 'convert', label: 'Convert', needsFile: true },
    ...(platform.radio ? [{ id: 'radio' as const, label: 'Radio', needsFile: false }] : []),
  ]);

  async function onDrop(event: DragEvent): Promise<void> {
    event.preventDefault();
    dragging = false;
    const file = event.dataTransfer?.files?.[0];
    if (!file) return;
    session.open(file.name, new Uint8Array(await file.arrayBuffer()));
    tab = 'overview';
  }

  async function openFile(): Promise<void> {
    if (await session.openWith(platform)) tab = 'overview';
  }
</script>

<svelte:head>
  <!-- eslint-disable-next-line svelte/no-at-html-tags -- a <style> element built by kindCss() from constants in bytemap.ts, no user input; Svelte has no other way to emit an unscoped style in the head -->
  {@html `<style>${kindCss()}</style>`}
</svelte:head>

<div
  class="app"
  class:dragging
  role="presentation"
  ondragover={(e) => {
    e.preventDefault();
    dragging = true;
  }}
  ondragleave={() => (dragging = false)}
  ondrop={onDrop}
>
  <header>
    <h1>jayt</h1>
    <span class="tagline">just a Yaesu tool · FTX-1 and FT-3185 codeplugs</span>
  </header>

  <FileBar {st} {session} onopen={openFile} />

  {#if st.error}
    <div class="banner error" role="alert">
      <span>{st.error}</span>
      <button type="button" onclick={() => session.clearError()}>Dismiss</button>
    </div>
  {/if}

  {#if !st.source && !(tab === 'radio' && platform.radio)}
    <section class="welcome">
      <h2>Open a codeplug file</h2>
      <p>
        An FTX-1 or FT-3185 memory image, RT Systems or ADMS-19 file, microphone SD file, FT-3185 clone stream, or a radio
        document (JSON or YAML). The format is found by content, whatever the file is called. Nothing leaves this page, and
        nothing is written to a radio.
      </p>
      <button type="button" class="primary" onclick={openFile}>Open a file…</button>
      <p class="hint">or drop a file anywhere on this page</p>
      {#if platform.radio}<button type="button" onclick={() => (tab = 'radio')}>Read from a radio…</button>{/if}
    </section>
  {:else}
    <nav class="tabs" aria-label="Views">
      {#each tabs as t (t.id)}
        <button type="button" class:active={tab === t.id} aria-current={tab === t.id ? 'page' : undefined} disabled={t.needsFile && !st.source} onclick={() => (tab = t.id)}>
          {t.label}
        </button>
      {/each}
    </nav>
    <main>
      {#if tab === 'radio' && platform.radio}
        <RadioPanel {platform} {session} onopened={() => (tab = 'overview')} />
      {:else if st.source && st.document}
        {#if tab === 'overview'}<Overview {st} {session} />
        {:else if tab === 'channels'}<ChannelGrid {st} {session} />
        {:else if tab === 'settings'}<SettingsForm {st} {session} />
        {:else if tab === 'bytes'}<BytesView {st} {session} />
        {:else if tab === 'diff'}<DiffView {st} {session} {platform} />
        {:else if tab === 'export'}<ExportImport {st} {session} {platform} />
        {:else if tab === 'convert'}<ConvertPanel {st} {session} {platform} />
        {/if}
      {/if}
    </main>
  {/if}

  <footer>
    All edits change the radio document, never a radio. Example values in this tool are made up. Sources and specification:
    the jayt repository.
  </footer>
</div>
