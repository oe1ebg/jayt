<script lang="ts">
  import { buildForm, codeMeaning, coerceInput, isRawEnum, rangeHint, settingsOf } from '../settingsForm.js';
  import type { FieldState } from '../settingsForm.js';
  import { radioOf } from '../doc.js';
  import { shortValue } from '../format.js';
  import type { Session, SessionState } from '../session.js';

  interface Props {
    st: SessionState;
    session: Session;
  }
  let { st, session }: Props = $props();

  let query = $state('');
  let errors: Record<string, string> = $state({});
  const form = $derived(st.document ? buildForm(st.document, radioOf(st.document), query) : { groups: [], absent: 0, shown: 0 });
  const hasSettings = $derived(st.document ? settingsOf(st.document) !== null : false);

  function commit(f: FieldState, input: string): void {
    const path = f.def.path;
    const c = coerceInput(f.def, input);
    if (!c.ok) {
      errors[path] = c.error;
      return;
    }
    if (c.value === f.value) {
      delete errors[path];
      return;
    }
    if (session.setSetting(path, c.value)) delete errors[path];
    else errors[path] = session.state.error ?? 'refused';
  }
</script>

<section>
  <h2>Settings</h2>
  {#if !hasSettings}
    <p class="muted">
      This file has no settings (a memory-channel image or file carries only channels). Open a menu file, an RT Systems file or
      a radio image with settings to see them here.
    </p>
  {:else}
    <div class="row">
      <label>
        Filter
        <input type="search" bind:value={query} placeholder="e.g. agc, dtmf, 01-03" />
      </label>
      <span class="muted">{form.shown} settings shown · {form.absent} items of the menu dictionary are not in this document</span>
    </div>

    {#each form.groups as g (g.name)}
      <details open={query !== '' || form.groups.length === 1}>
        <summary>{g.name}</summary>
        {#each g.subgroups as sg (sg.name)}
          {#if sg.name}<h4>{sg.name}</h4>{/if}
          <div class="settings">
            {#each sg.fields as f (f.def.path)}
              <div class="setting" class:bad={errors[f.def.path]}>
                <label for={`s-${f.def.path}`}>
                  {f.def.name}
                  <span class="key" title={`dictionary key ${f.def.key}; evidence ${f.def.evidence}`}>{f.def.key}</span>
                </label>
                {#if isRawEnum(f.def, f.value)}
                  <code class="json" id={`s-${f.def.path}`}>raw value {String(f.value)}</code>
                {:else if f.def.type === 'enum'}
                  <select id={`s-${f.def.path}`} value={String(f.value)} onchange={(e) => commit(f, e.currentTarget.value)}>
                    {#each f.def.values ?? [] as v (String(v))}<option value={String(v)}>{String(v)}</option>{/each}
                  </select>
                {:else if f.def.type === 'readonly'}
                  <code class="json" id={`s-${f.def.path}`}>{shortValue(f.value, 100)}</code>
                {:else}
                  <input id={`s-${f.def.path}`} type="text" inputmode={f.def.type === 'text' ? 'text' : 'numeric'} value={String(f.value)} onchange={(e) => commit(f, e.currentTarget.value)} />
                {/if}
                <span class="hint">
                  {#if isRawEnum(f.def, f.value)}The file holds a value that has no name in the spec; it is kept as it is.{/if}
                  {rangeHint(f.def)}{#if f.def.type === 'code'} {codeMeaning(f.def, f.value) ?? ''}{/if}
                </span>
                {#if errors[f.def.path]}<span class="error-text" role="alert">{errors[f.def.path]}</span>{/if}
              </div>
            {/each}
          </div>
        {/each}
      </details>
    {/each}
  {/if}
</section>
