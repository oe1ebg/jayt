<script lang="ts">
  import type { ClassifiedPort, RadioKey } from 'jayt';
  import type { OpenedFile, Platform, ReadCapture, WritePlan, WriteResult } from '../platform.js';
  import {
    chooseBackupFolder,
    chosenPort,
    describePlan,
    describeWriteResult,
    hasWriteFlow,
    identifyRadio,
    isWritablePlan,
    offeredPorts,
    planImageWrite,
    planRefusalText,
    readFromRadio,
    readOptIns,
    saveCapture,
    writeReadiness,
    writeToRadio,
  } from '../radio.js';
  import type { Identity } from '../radio.js';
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
  let identity: Identity | null = $state(null);
  // the opt-ins of the read path the spec defines for the radio shown; all off until the user ticks one
  const optInChoices = $derived(readOptIns(radio));
  let optIns: string[] = $state([]);
  let record = $state(false);
  let capture: ReadCapture | null = $state(null);
  let captureNote = $state('');

  // the write flow (desktop only): plan an image, choose the backup folder, type the radio's name, write
  const writeFlow = $derived(hasWriteFlow(platform));
  let plan: WritePlan | null = $state(null);
  let backupDir: string | null = $state(null);
  let typed = $state('');
  let written: WriteResult | null = $state(null);
  let writeMessage = $state('');
  const readiness = $derived(writeReadiness(plan, backupDir, typed, busy));

  $effect(() => {
    // a choice that does not exist for the radio shown (the FT-3185 has none) is not kept
    const keys = new Set(optInChoices.map((o) => o.key));
    if (optIns.some((k) => !keys.has(k))) optIns = optIns.filter((k) => keys.has(k));
  });

  function toggle(key: string, on: boolean): void {
    optIns = on ? [...optIns.filter((k) => k !== key), key] : optIns.filter((k) => k !== key);
  }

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

  async function identify(): Promise<void> {
    busy = true;
    progress = '';
    identity = null;
    message = '';
    const r = await identifyRadio(platform, port, radio);
    busy = false;
    if (r.ok) identity = r.value;
    else message = r.error;
  }

  async function read(): Promise<void> {
    busy = true;
    progress = '';
    image = null;
    capture = null;
    captureNote = '';
    const r = await readFromRadio(platform, port, radio, (t) => (progress = t), {
      ...(search && radio === 'ftx1' ? { baud: 'auto' as const } : {}),
      optIns,
      capture: record,
      onCapture: (c) => {
        capture = c;
        if (c.kind === 'saved') captureNote = c.path ? `The recording was saved to ${c.path}.` : 'The recording was not saved.';
      },
    });
    busy = false;
    if (!r.ok) {
      message = r.error;
      return;
    }
    message = '';
    image = r.value;
    if (session.open(r.value.name, r.value.bytes)) onopened();
  }

  async function planWrite(): Promise<void> {
    busy = true;
    progress = '';
    writeMessage = '';
    written = null;
    typed = '';
    const r = await planImageWrite(platform, port);
    busy = false;
    if (!r.ok) {
      plan = null;
      writeMessage = r.error;
    } else if (r.value) {
      plan = r.value;
      if (!isWritablePlan(r.value)) writeMessage = planRefusalText(r.value);
    }
  }

  async function chooseBackup(): Promise<void> {
    const r = await chooseBackupFolder(platform);
    if (!r.ok) writeMessage = r.error;
    else if (r.value) {
      backupDir = r.value;
      writeMessage = '';
    }
  }

  async function writeRadio(): Promise<void> {
    if (!plan || !readiness.ready) return;
    busy = true;
    progress = '';
    writeMessage = '';
    written = null;
    const r = await writeToRadio(platform, plan, typed, (t) => (progress = t));
    busy = false;
    // a plan is single use: whatever came back, the user plans again for the next attempt
    plan = null;
    typed = '';
    if (r.ok) {
      written = r.value;
      writeMessage = describeWriteResult(r.value);
    } else writeMessage = r.error;
  }

  async function save(): Promise<void> {
    if (image) await platform.saveBytes(image.name, image.bytes);
  }

  async function saveRecording(): Promise<void> {
    if (!capture) return;
    captureNote = (await saveCapture(platform, capture)) ? 'The recording was saved.' : 'The recording was not saved.';
  }
</script>

<section>
  <h2>Read from a radio</h2>
  {#if unavailable}
    <p role="alert">{unavailable}</p>
    <p class="muted">Everything else in this tool works without a radio.</p>
  {:else}
    <p>
      Reads an image from the radio and opens it here. Reading changes nothing in the radio. Connect the radio and switch it on
      first.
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
        <button type="button" onclick={identify} disabled={busy || !port}>Identify</button>
      {/if}
      <button type="button" class="primary" onclick={read} disabled={busy || !port}>Read</button>
      {#if image}<button type="button" onclick={save}>Save image</button>{/if}
    </div>
    <div class="row wrap">
      {#each optInChoices as o (o.key)}
        <label title={o.doc}>
          <input type="checkbox" checked={optIns.includes(o.key)} onchange={(e) => toggle(o.key, e.currentTarget.checked)} disabled={busy} />
          Also read: {o.label}
        </label>
      {/each}
      <label title="Keep every frame sent and received, with time stamps, as a transcript file (the format of the jayt command-line tool).">
        <input type="checkbox" bind:checked={record} disabled={busy} /> Record the exchange
      </label>
    </div>
    {#each optInChoices as o (o.key)}
      {#if optIns.includes(o.key)}<p class="muted">{o.label}: {o.doc}</p>{/if}
    {/each}
    {#if note}<p class="muted">{note}</p>{/if}
    {#if identity}
      <p>{identity.line}</p>
      <dl class="facts">
        {#each identity.rows as [label, value] (label)}<dt>{label}</dt><dd>{value}</dd>{/each}
      </dl>
    {/if}
    {#if writeFlow}
      <h2>Write an image to the radio</h2>
      <p>
        Choose the image file to write. The program checks it and shows the plan; nothing is sent while you look at it. A write
        reads the whole radio first and stores that backup in the folder you choose, then writes, reads back and compares.
      </p>
      <div class="row wrap">
        <button type="button" onclick={planWrite} disabled={busy || !port}>Choose image and show plan…</button>
        <button type="button" onclick={chooseBackup} disabled={busy}>Choose backup folder…</button>
      </div>
      {#if backupDir}<p class="muted">Backup folder: {backupDir}</p>{/if}
      {#if plan}
        <dl class="facts">
          {#each describePlan(plan) as [label, value] (label)}<dt>{label}</dt><dd>{value}</dd>{/each}
        </dl>
        {#if isWritablePlan(plan)}
          <ol class="muted">
            {#each plan.steps as step (step)}<li>{step}</li>{/each}
          </ol>
          {#if !plan.liveWritesEnabled}
            <p role="status">
              Live writes to a radio are not enabled in this build: pressing Write ends with a refusal, and nothing is opened or sent.
              Use your existing tools to change the radio.
            </p>
          {/if}
          <div class="row wrap">
            <label>
              Type {plan.confirmation} to confirm
              <input type="text" bind:value={typed} disabled={busy} autocomplete="off" spellcheck="false" />
            </label>
            <button type="button" class="primary" onclick={writeRadio} disabled={!readiness.ready}>Write to radio</button>
          </div>
          {#if !readiness.ready}<p class="muted">Still needed: {readiness.missing}.</p>{/if}
        {/if}
      {/if}
      {#if written}<p class="muted">Frames: {written.frames}.</p>{/if}
      {#if writeMessage}<p class={written?.status === 'completed' ? '' : 'error-text'} role="alert">{writeMessage}</p>{/if}
    {/if}
  {/if}
  {#if progress}<p class="muted">{progress}</p>{/if}
  {#if capture}
    <p class="muted">
      {#if capture.kind === 'document'}
        The exchange was recorded.
        <button type="button" onclick={saveRecording}>Save recording</button>
      {/if}
      {captureNote}
    </p>
  {/if}
  {#if message}<p class="error-text" role="alert">{message}</p>{/if}
</section>
