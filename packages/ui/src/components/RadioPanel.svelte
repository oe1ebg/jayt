<script lang="ts">
  import type { ClassifiedPort, RadioKey } from 'jayt';
  import type { OpenedFile, Platform } from '../platform.js';
  import { chosenPort, offeredPorts, readFromRadio } from '../radio.js';
  import type { Session } from '../session.js';

  interface Props {
    platform: Platform;
    session: Session;
    onopened: () => void;
  }
  let { platform, session, onopened }: Props = $props();

  // a host with a port dialog (WebSerial) lists nothing until the user has chosen a port
  const dialog = $derived(typeof platform.radio?.choosePort === 'function');
  const unavailable = $derived(platform.radio?.unavailable);

  let ports: ClassifiedPort[] = $state([]);
  let port = $state('');
  let radio: RadioKey = $state('ftx1');
  let search = $state(false);
  let progress = $state('');
  let message = $state('');
  let note = $state('');
  let busy = $state(false);
  let image: OpenedFile | null = $state(null);

  async function refresh(): Promise<void> {
    const r = await offeredPorts(platform);
    if (r.ok) {
      ports = r.value;
      message = r.value.length === 0 ? 'No serial port that can be a programming port was found.' : '';
      if (!port && r.value[0]) port = r.value[0].name;
    } else message = r.error;
  }

  async function choose(): Promise<void> {
    const r = await chosenPort(platform);
    if (!r.ok) {
      message = r.error;
      return;
    }
    if (!r.value) return;
    message = '';
    note = `${r.value.name}: ${r.value.role_text ?? r.value.reason}`;
    await refresh();
    port = r.value.name;
    if (r.value.radio === 'ftx1' || r.value.radio === 'ft3185') radio = r.value.radio;
  }

  async function read(): Promise<void> {
    busy = true;
    progress = '';
    image = null;
    const r = await readFromRadio(platform, port, radio, (t) => (progress = t), search && radio === 'ftx1' ? { baud: 'auto' } : {});
    busy = false;
    if (!r.ok) {
      message = r.error;
      return;
    }
    message = '';
    image = r.value;
    if (session.open(r.value.name, r.value.bytes)) onopened();
  }

  async function save(): Promise<void> {
    if (image) await platform.saveBytes(image.name, image.bytes);
  }
</script>

<section>
  <h2>Read from a radio</h2>
  {#if unavailable}
    <p role="alert">{unavailable}</p>
    <p class="muted">Everything else in this tool works without a radio.</p>
  {:else}
    <p>
      Reads an image from the radio and opens it here. This only reads: nothing in this program writes to a radio. Connect the radio
      and switch it on first.
    </p>
    <div class="row wrap">
      {#if dialog}
        <button type="button" onclick={choose} disabled={busy}>Choose port…</button>
      {:else}
        <button type="button" onclick={refresh}>Find ports</button>
      {/if}
      <label>
        Port
        <select bind:value={port}>
          {#each ports as p (p.name)}<option value={p.name}>{p.name}{p.radio_name ? ` (${p.radio_name})` : ''}</option>{/each}
        </select>
      </label>
      <label>
        Radio
        <select bind:value={radio}>
          <option value="ftx1">FTX-1</option>
          <option value="ft3185">FT-3185</option>
        </select>
      </label>
      {#if radio === 'ftx1'}
        <label><input type="checkbox" bind:checked={search} /> Search the baud rate</label>
      {/if}
      <button type="button" class="primary" onclick={read} disabled={busy || !port}>Read</button>
      {#if image}<button type="button" onclick={save}>Save image</button>{/if}
    </div>
    {#if note}<p class="muted">{note}</p>{/if}
  {/if}
  {#if progress}<p class="muted">{progress}</p>{/if}
  {#if message}<p class="error-text" role="alert">{message}</p>{/if}
</section>
