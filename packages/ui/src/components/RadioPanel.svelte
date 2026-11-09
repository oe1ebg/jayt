<script lang="ts">
  import type { ClassifiedPort, RadioKey } from 'jayt';
  import type { Platform } from '../platform.js';
  import { offeredPorts, readFromRadio } from '../radio.js';
  import type { Session } from '../session.js';

  interface Props {
    platform: Platform;
    session: Session;
    onopened: () => void;
  }
  let { platform, session, onopened }: Props = $props();

  let ports: ClassifiedPort[] = $state([]);
  let port = $state('');
  let radio: RadioKey = $state('ftx1');
  let progress = $state('');
  let message = $state('');
  let busy = $state(false);

  async function refresh(): Promise<void> {
    const r = await offeredPorts(platform);
    if (r.ok) {
      ports = r.value;
      message = r.value.length === 0 ? 'No serial port that can be a programming port was found.' : '';
      if (!port && r.value[0]) port = r.value[0].name;
    } else message = r.error;
  }

  async function read(): Promise<void> {
    busy = true;
    progress = '';
    const r = await readFromRadio(platform, port, radio, (t) => (progress = t));
    busy = false;
    if (!r.ok) {
      message = r.error;
      return;
    }
    message = '';
    if (session.open(r.value.name, r.value.bytes)) onopened();
  }
</script>

<section>
  <h2>Read from a radio</h2>
  <p>
    Reads an image from the radio and opens it here. This only reads: nothing in this program writes to a radio. Connect the radio
    and switch it on first.
  </p>
  <div class="row wrap">
    <button type="button" onclick={refresh}>Find ports</button>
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
    <button type="button" class="primary" onclick={read} disabled={busy || !port}>Read</button>
  </div>
  {#if progress}<p class="muted">{progress}</p>{/if}
  {#if message}<p class="error-text" role="alert">{message}</p>{/if}
</section>
