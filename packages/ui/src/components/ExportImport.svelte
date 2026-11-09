<script lang="ts">
  import { formatBytes } from '../format.js';
  import type { Platform } from '../platform.js';
  import type { Session, SessionState } from '../session.js';
  import { hasUnknownHex } from '../doc.js';

  interface Props {
    st: SessionState;
    session: Session;
    platform: Platform;
  }
  let { st, session, platform }: Props = $props();

  let unknownHex = $state(true);
  let to = $state('');
  let country = $state('');
  let region = $state('');
  let force = $state(false);
  let pasted = $state('');

  const canUnknown = $derived(st.document ? hasUnknownHex(st.document) : false);
  const buildNote = $derived(
    st.source?.kind === 'file'
      ? 'The file you opened supplies what the document does not express (it is the template).'
      : 'There is no file to use as a template: choose a target format and, for an FT-3185, a region.',
  );

  function runBuild(): void {
    session.build({ to: to.trim(), country: country.trim(), region: region.trim(), force });
  }
</script>

<section>
  <h2>Export the document</h2>
  <p>The radio document is the data of the file in the spec's own names, as JSON or YAML text.</p>
  {#if canUnknown}
    <label class="check">
      <input type="checkbox" bind:checked={unknownHex} />
      Include <code>unknown_hex</code> (lossless: the bytes the spec does not decode yet, needed to rebuild the file byte for byte)
    </label>
  {/if}
  <div class="row">
    <button type="button" class="primary" onclick={() => session.saveDocument(platform, 'json', unknownHex)}>Save as JSON…</button>
    <button type="button" onclick={() => session.saveDocument(platform, 'yaml', unknownHex)}>Save as YAML…</button>
  </div>
</section>

<section>
  <h2>Import a document</h2>
  <p>
    An exported document, edited anywhere, replaces the document you are working on. It is checked, and the replacement can be
    undone.
  </p>
  <div class="row">
    <button type="button" class="primary" onclick={() => session.importWith(platform)}>Import a JSON or YAML file…</button>
  </div>
  <label>
    Or paste JSON or YAML
    <textarea rows="6" bind:value={pasted} placeholder="radio: FTX-1&#10;channels: []"></textarea>
  </label>
  <button type="button" onclick={() => session.importText(pasted, 'pasted document')} disabled={pasted.trim() === ''}>Import the pasted text</button>
</section>

<section>
  <h2>Build a file</h2>
  <p>{buildNote} The built file is checked first; a file with errors is refused unless you force it.</p>
  <div class="row wrap">
    <label>Target format (optional)<input type="text" bind:value={to} placeholder="same as the source" /></label>
    <label>RadioCountry (RT Systems files)<input type="text" bind:value={country} placeholder="e.g. US" /></label>
    <label>Region (FT-3185 without a template)<input type="text" bind:value={region} placeholder="USA, Asia or Europe" /></label>
    <label class="check"><input type="checkbox" bind:checked={force} /> Force (build even with check errors)</label>
  </div>
  <div class="row">
    <button type="button" class="primary" onclick={runBuild}>Build</button>
    {#if st.built}<button type="button" onclick={() => session.saveBuilt(platform)}>Save {st.built.name}…</button>{/if}
  </div>
  {#if st.built}
    <p class={`verdict ${st.built.result.errors ? 'error' : st.built.result.warnings ? 'warning' : 'ok'}`}>
      Built {formatBytes(st.built.result.bytes)}: {st.built.result.errors} errors, {st.built.result.warnings} warnings in the check of the built file.
    </p>
    {#if st.built.result.notes.length > 0}
      <ul>{#each st.built.result.notes as n, i (i)}<li>{n}</li>{/each}</ul>
    {/if}
  {/if}
</section>
