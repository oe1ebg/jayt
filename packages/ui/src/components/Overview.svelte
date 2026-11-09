<script lang="ts">
  import { summarize } from '../findings.js';
  import { formatBytes } from '../format.js';
  import type { SessionState } from '../session.js';
  import FindingsTable from './FindingsTable.svelte';

  import type { Session } from '../session.js';

  interface Props {
    st: SessionState;
    session: Session;
  }
  let { st, session }: Props = $props();
  let country = $state('');
  const hasArs = $derived(st.source?.detected ? /^ftx1_(rt|adms)$/.test(st.source.detected.format) : false);

  const input = $derived(summarize(st.inputReport));
  const current = $derived(summarize(st.report));
</script>

{#if st.source}
  <section>
    <h2>Check</h2>
    <p class={`verdict ${input.level}`}>
      {st.source.kind === 'file' ? 'The file' : 'The document'} <strong>{st.source.name}</strong>: {input.headline}.
    </p>
    <FindingsTable summary={input} />
  </section>

  {#if st.dirty}
    <section>
      <h2>Check of the edited document</h2>
      <p class={`verdict ${current.level}`}>{current.headline}.</p>
      <FindingsTable summary={current} />
      <h3>Edits</h3>
      <ol class="log">
        {#each st.log as line, i (i)}<li>{line}</li>{/each}
      </ol>
    </section>
  {/if}

  <section>
    <h2>The file</h2>
    <dl class="facts">
      <dt>Name</dt>
      <dd>{st.source.name}</dd>
      <dt>Size</dt>
      <dd>{formatBytes(st.source.bytes.length)} ({st.source.bytes.length} bytes)</dd>
      {#if st.source.detected}
        <dt>Format</dt>
        <dd>{st.source.detected.format}</dd>
        <dt>Radio</dt>
        <dd>{st.source.detected.radio}</dd>
        <dt>Layout</dt>
        <dd>{st.source.detected.layout}</dd>
        {#if st.source.detected.image_state}<dt>Image state</dt><dd>{st.source.detected.image_state}</dd>{/if}
        {#if st.source.detected.sd_kind}<dt>SD file kind</dt><dd>{st.source.detected.sd_kind}</dd>{/if}
      {/if}
    </dl>
    {#if hasArs && st.source}
      <div class="row wrap">
        <label>
          RadioCountry (for the ARS tables; a name such as US, or its number)
          <input type="text" bind:value={country} placeholder={st.country || 'not given'} />
        </label>
        <button type="button" onclick={() => st.source && session.open(st.source.name, st.source.bytes, { country })}>Read the file again with it</button>
      </div>
    {/if}
    {#if st.source.detected && st.source.detected.notes.length > 0}
      <h3>Notes</h3>
      <ul>
        {#each st.source.detected.notes as note, i (i)}<li>{note}</li>{/each}
      </ul>
    {/if}
    {#if st.inputReport && st.inputReport.notes.length > 0}
      <ul>
        {#each st.inputReport.notes as note, i (i)}<li>{note}</li>{/each}
      </ul>
    {/if}
  </section>
{/if}
