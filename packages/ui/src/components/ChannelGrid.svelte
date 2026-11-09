<script lang="ts">
  import { categories, cellText, changedFields, columnsFor, entryFields, entryKey, parseFieldInput } from '../channels.js';
  import type { EntryField } from '../channels.js';
  import { shortValue } from '../format.js';
  import type { Session, SessionState } from '../session.js';

  interface Props {
    st: SessionState;
    session: Session;
  }
  let { st, session }: Props = $props();

  const cats = $derived(st.document ? categories(st.document) : []);
  let catId = $state('channels');
  const cat = $derived(cats.find((c) => c.id === catId) ?? cats[0]);
  const columns = $derived(cat ? columnsFor(cat.entries) : []);

  let selected: number | null = $state(null);
  let draft: Record<string, string | boolean> = $state({});
  let formError = $state('');
  let newSlot = $state('');

  const entry = $derived(cat && selected !== null ? cat.entries[selected] : undefined);
  const fields: EntryField[] = $derived(entry ? entryFields(entry) : []);

  function select(i: number): void {
    selected = i;
    formError = '';
    const e = cat?.entries[i];
    const d: Record<string, string | boolean> = {};
    if (e) for (const f of entryFields(e)) if (f.kind === 'text' || f.kind === 'number') d[f.key] = String(f.value);
    else if (f.kind === 'boolean') d[f.key] = Boolean(f.value);
    draft = d;
  }

  function chooseCategory(id: string): void {
    catId = id;
    selected = null;
    draft = {};
    formError = '';
  }

  function apply(): void {
    if (!cat || !cat.editList || !entry) return;
    const slot = entry['slot'];
    if (typeof slot !== 'number') {
      formError = 'this entry has no slot number';
      return;
    }
    const edited: Record<string, string | number | boolean> = {};
    for (const f of fields) {
      if (f.kind === 'complex') continue;
      const raw = draft[f.key];
      if (raw === undefined) continue;
      const parsed = parseFieldInput(f.kind, raw);
      if (!parsed.ok) {
        formError = `${f.key}: ${parsed.error}`;
        return;
      }
      edited[f.key] = parsed.value;
    }
    const changes = changedFields(entry, edited);
    formError = '';
    if (Object.keys(changes).length === 0) return;
    if (session.setChannel(cat.editList, slot, changes) && selected !== null) select(selected);
  }

  function remove(): void {
    if (!cat || !cat.editList || !entry) return;
    const slot = entry['slot'];
    if (typeof slot !== 'number') return;
    if (session.deleteChannels(cat.editList, [slot])) selected = null;
  }

  function create(): void {
    if (!cat || !cat.editList) return;
    const n = Number(newSlot);
    if (newSlot.trim() === '' || !Number.isInteger(n) || n < 0) {
      formError = 'enter a slot number (a whole number)';
      return;
    }
    formError = '';
    if (session.setChannel(cat.editList, n, {})) newSlot = '';
  }
</script>

<section>
  <h2>Channels</h2>
  <div class="row">
    <label>
      Category
      <select value={cat?.id ?? ''} onchange={(e) => chooseCategory(e.currentTarget.value)}>
        {#each cats as c (c.id)}
          <option value={c.id}>{c.label} ({c.entries.length})</option>
        {/each}
      </select>
    </label>
    {#if cat && !cat.editList}
      <span class="muted">Read only here. To change this list, export the document, edit it and import it.</span>
    {/if}
  </div>

  {#if cat && cat.entries.length === 0}
    <p class="muted">This list is empty.</p>
  {/if}

  <div class="split">
    {#if cat && cat.entries.length > 0}
      <div class="tablewrap grid">
        <table>
          <thead>
            <tr>{#each columns as c (c.key)}<th>{c.label}</th>{/each}</tr>
          </thead>
          <tbody>
            {#each cat.entries as e, i (i)}
              <tr class:selected={selected === i} onclick={() => select(i)} tabindex="0" onkeydown={(ev) => (ev.key === 'Enter' || ev.key === ' ') && select(i)}>
                {#each columns as c (c.key)}<td>{cellText(e, c.key)}</td>{/each}
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}

    {#if entry && cat}
      <aside class="detail">
        <h3>{cat.label}, {entryKey(entry, selected ?? 0)}</h3>
        <form
          onsubmit={(ev) => {
            ev.preventDefault();
            apply();
          }}
        >
          {#each fields as f (f.key)}
            {#if f.kind === 'complex'}
              <div class="field">
                <span class="label">{f.key}</span>
                <code class="json">{shortValue(f.value, 120)}</code>
              </div>
            {:else if f.kind === 'boolean'}
              <label class="field check">
                <input type="checkbox" disabled={!cat.editList} checked={Boolean(draft[f.key])} onchange={(ev) => (draft[f.key] = ev.currentTarget.checked)} />
                {f.key}
              </label>
            {:else}
              <label class="field">
                <span class="label">{f.key}</span>
                <input
                  type="text"
                  inputmode={f.kind === 'number' ? 'numeric' : 'text'}
                  disabled={!cat.editList}
                  value={String(draft[f.key] ?? '')}
                  oninput={(ev) => (draft[f.key] = ev.currentTarget.value)}
                />
              </label>
            {/if}
          {/each}
          {#if formError}<p class="error-text" role="alert">{formError}</p>{/if}
          {#if cat.editList}
            <div class="row">
              <button type="submit" class="primary">Apply</button>
              <button type="button" onclick={remove}>Delete this entry</button>
            </div>
          {/if}
        </form>
      </aside>
    {/if}
  </div>

  {#if cat?.editList}
    <div class="row addrow">
      <label>
        New entry in slot
        <input type="text" inputmode="numeric" bind:value={newSlot} placeholder="e.g. 40" />
      </label>
      <button type="button" onclick={create}>Create</button>
      <span class="muted">The core fills a new entry with its defaults.</span>
    </div>
  {/if}
</section>
