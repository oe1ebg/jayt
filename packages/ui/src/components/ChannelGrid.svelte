<script lang="ts">
  import { ADDRESS_KEYS, addressOf, categories, cellText, changedFields, columnsFor, entryFields, entryKey, parseFieldInput } from '../channels.js';
  import type { EntryField } from '../channels.js';
  import { shortValue } from '../format.js';
  import type { Session, SessionState } from '../session.js';

  interface Props {
    st: SessionState;
    session: Session;
  }
  let { st, session }: Props = $props();

  const cats = $derived(st.document ? categories(st.document, session.lists()) : []);
  let catId = $state('channels');
  const cat = $derived(cats.find((c) => c.id === catId) ?? cats[0]);
  const columns = $derived(cat ? columnsFor(cat.entries) : []);

  let selected: number | null = $state(null);
  let draft: Record<string, string | boolean> = $state({});
  let formError = $state('');
  let newSlot = $state('');
  let newSlotError = $state('');
  const newSlotErrorId = 'new-slot-error';

  const entry = $derived(cat && selected !== null ? cat.entries[selected] : undefined);
  const fields: EntryField[] = $derived(entry ? entryFields(entry) : []);

  function select(i: number): void {
    selected = i;
    formError = '';
    newSlotError = '';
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
    newSlotError = '';
  }

  function apply(): void {
    if (!cat || !cat.list || !entry || selected === null) return;
    const slot = addressOf(cat.list, entry, selected);
    if (slot === undefined) {
      formError = `this entry has no ${cat.list.address}`;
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
    if (session.setChannel(cat.list.list, slot, changes) && selected !== null) select(selected);
  }

  function remove(): void {
    if (!cat || !cat.list || !cat.list.delete || !entry || selected === null) return;
    const slot = addressOf(cat.list, entry, selected);
    if (slot === undefined) return;
    if (session.deleteChannels(cat.list.list, [slot])) selected = null;
  }

  function create(): void {
    if (!cat || !cat.list || !cat.list.create) return;
    const n = Number(newSlot);
    if (newSlot.trim() === '' || !Number.isInteger(n) || n < 0) {
      newSlotError = 'enter a slot number (a whole number)';
      return;
    }
    newSlotError = '';
    if (session.setChannel(cat.list.list, n, {})) newSlot = '';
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
    {#if cat && !cat.list}
      <span class="muted">Read only here. To change this list, export the document, edit it and import it.</span>
    {:else if cat?.list && !cat.list.delete}
      <span class="muted">
        {cat.list.fixed_size !== null ? `${cat.list.fixed_size} fixed entries` : 'Fixed entries'}, addressed by {cat.list.address}: they can be changed, not removed.
      </span>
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
                <input type="checkbox" disabled={!cat.list || ADDRESS_KEYS.includes(f.key)} checked={Boolean(draft[f.key])} onchange={(ev) => (draft[f.key] = ev.currentTarget.checked)} />
                {f.key}
              </label>
            {:else}
              <label class="field">
                <span class="label">{f.key}</span>
                <input
                  type="text"
                  inputmode={f.kind === 'number' ? 'numeric' : 'text'}
                  disabled={!cat.list || ADDRESS_KEYS.includes(f.key)}
                  value={String(draft[f.key] ?? '')}
                  oninput={(ev) => (draft[f.key] = ev.currentTarget.value)}
                />
              </label>
            {/if}
          {/each}
          {#if formError}<p class="error-text" role="alert">{formError}</p>{/if}
          {#if cat.list}
            <div class="row">
              <button type="submit" class="primary">Apply</button>
              {#if cat.list.delete}<button type="button" onclick={remove}>Delete this entry</button>{/if}
            </div>
          {/if}
        </form>
      </aside>
    {/if}
  </div>

  {#if cat?.list?.create}
    <div class="row addrow">
      <label>
        New entry in slot
        <input
          type="text"
          inputmode="numeric"
          bind:value={newSlot}
          oninput={() => (newSlotError = '')}
          placeholder="e.g. 40"
          aria-invalid={newSlotError ? 'true' : undefined}
          aria-describedby={newSlotError ? newSlotErrorId : undefined}
        />
      </label>
      <button type="button" onclick={create}>Create</button>
      <span class="muted">The core fills a new entry with its defaults.</span>
      {#if newSlotError}<p class="error-text" role="alert" id={newSlotErrorId} aria-label="Slot error">{newSlotError}</p>{/if}
    </div>
  {/if}
</section>
