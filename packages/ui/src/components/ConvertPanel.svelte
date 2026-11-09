<script lang="ts">
  import { otherRadio, radioOf } from '../doc.js';
  import type { Platform } from '../platform.js';
  import type { Session, SessionState } from '../session.js';
  import { regionsFor } from '../settingsForm.js';

  interface Props {
    st: SessionState;
    session: Session;
    platform: Platform;
  }
  let { st, session, platform }: Props = $props();

  let region = $state('');
  let to = $state('');
  let force = $state(false);

  const from = $derived(st.document ? radioOf(st.document) : null);
  const target = $derived(from ? otherRadio(from) : null);
  const regions = $derived(target ? regionsFor(target) : []);

  async function pickTemplate(): Promise<void> {
    const file = await platform.openFile({ title: `Open a ${target ?? ''} file to merge into (optional)` });
    if (file) session.setTemplate(file.name, file.bytes);
  }
</script>

<section>
  <h2>Convert to the other radio</h2>
  {#if from && target}
    <p>
      Convert this {from} document to the <strong>{target}</strong>. What the other radio cannot hold is dropped or defaulted, and each
      such decision is listed as a note.
    </p>
    <div class="row wrap">
      {#if regions.length > 0}
        <label>
          Region (factory defaults of the {target})
          <select bind:value={region}>
            <option value="">(none)</option>
            {#each regions as r (r)}<option value={r}>{r}</option>{/each}
          </select>
        </label>
      {/if}
      <label>Also build as a file of format (optional)<input type="text" bind:value={to} placeholder="e.g. a format key" /></label>
      <label class="check"><input type="checkbox" bind:checked={force} /> Force the built file</label>
    </div>
    <div class="row">
      <button type="button" onclick={pickTemplate}>Merge into a {target} file…</button>
      {#if st.template}
        <span class="chip">{st.template.name}</span>
        <button type="button" onclick={() => session.clearTemplate()}>Remove</button>
      {:else}
        <span class="muted">Without one, the {target} document starts from the spec's defaults{target === 'FT-3185' ? ' (a region is needed to build a file)' : ''}.</span>
      {/if}
    </div>
    <div class="row">
      <button type="button" class="primary" onclick={() => session.convert({ region, to: to.trim(), force })}>Convert</button>
    </div>

    {#if st.conversion}
      <h3>Result: {st.conversion.from} to {st.conversion.to}</h3>
      {#if st.conversion.result.notes.length === 0}
        <p class="muted">The conversion made no notes.</p>
      {:else}
        <ul class="notes">{#each st.conversion.result.notes as n, i (i)}<li>{n}</li>{/each}</ul>
      {/if}
      <div class="row wrap">
        <button type="button" class="primary" onclick={() => session.saveConverted(platform, 'json')}>Save document as JSON…</button>
        <button type="button" onclick={() => session.saveConverted(platform, 'yaml')}>Save document as YAML…</button>
        {#if st.conversion.result.file}
          <button type="button" onclick={() => session.saveConverted(platform, 'file')}>Save the converted file…</button>
        {/if}
        <button type="button" onclick={() => session.adoptConversion()}>Continue editing the converted document</button>
      </div>
      {#if st.conversion.result.file}
        <p class={`verdict ${st.conversion.result.file.errors ? 'error' : st.conversion.result.file.warnings ? 'warning' : 'ok'}`}>
          Converted file: {st.conversion.result.file.bytes} bytes, {st.conversion.result.file.errors} errors and {st.conversion.result.file.warnings} warnings in its check.
        </p>
      {/if}
    {/if}
  {/if}
</section>
