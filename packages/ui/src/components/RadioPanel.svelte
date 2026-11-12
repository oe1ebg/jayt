<script lang="ts">
  import { untrack } from 'svelte';
  import type { ClassifiedPort, RadioKey } from 'jayt';
  import type { Platform, ProgressAction, WritePlan, WriteResult } from '../platform.js';
  import {
    chooseBackupFolder,
    chosenPort,
    describePlan,
    describeWriteResult,
    hasWriteFlow,
    identifyRadio,
    isWritablePlan,
    offeredPorts,
    operatorHints,
    planImageWrite,
    planOperatorHints,
    planRefusalText,
    progressView,
    radioOfPort,
    readIntoSession,
    readOptIns,
    saveLastImage,
    saveLastRecording,
    writeReadiness,
    writeToRadio,
  } from '../radio.js';
  import type { Identity, ProgressView } from '../radio.js';
  import type { LastRead, Session } from '../session.js';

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
  // the radio is the one the port's classification names; the user chooses only when the port does not say
  let manualRadio: RadioKey = $state('ftx1');
  const detected = $derived(radioOfPort(ports, port));
  const radio: RadioKey = $derived(detected?.radio ?? manualRadio);
  let search = $state(false);
  let progress: ProgressView | null = $state(null);
  let message = $state('');
  let note = $state('');
  let busy = $state(false);
  let identity: Identity | null = $state(null);
  // the opt-ins of the read path the spec defines for the radio shown; all off until the user ticks one
  const optInChoices = $derived(readOptIns(radio));
  let optIns: string[] = $state([]);
  let record = $state(false);
  // the last read lives in the session: this panel is unmounted whenever another tab is shown
  let last = $state<LastRead | null>(untrack(() => session.lastRead.get()));
  $effect(() => session.lastRead.subscribe((v) => (last = v)));
  const image = $derived(last?.image ?? null);
  const capture = $derived(last?.capture ?? null);
  const captureNote = $derived(last?.captureNote ?? '');
  const readHints = $derived(operatorHints(radio, 'read'));

  // the write flow (desktop only): plan an image, choose the backup folder, type the radio's name, write
  const writeFlow = $derived(hasWriteFlow(platform));
  let plan: WritePlan | null = $state(null);
  let backupDir: string | null = $state(null);
  let typed = $state('');
  let written: WriteResult | null = $state(null);
  let writeMessage = $state('');
  const readiness = $derived(writeReadiness(plan, backupDir, typed, busy));
  const writeHints = $derived(planOperatorHints(plan));
  const onProgress = (_text: string, action: ProgressAction): void => {
    progress = progressView(action);
  };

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
    // the port just chosen is classified even when the list did not repeat it
    if (!ports.some((p) => p.name === r.value!.name)) ports = [...ports, r.value];
    port = r.value.name;
  }

  async function identify(): Promise<void> {
    busy = true;
    progress = null;
    identity = null;
    message = '';
    const r = await identifyRadio(platform, port, radio);
    busy = false;
    if (r.ok) identity = r.value;
    else message = r.error;
  }

  async function read(): Promise<void> {
    busy = true;
    progress = null;
    const r = await readIntoSession(platform, session, port, radio, onProgress, {
      ...(search && radio === 'ftx1' ? { baud: 'auto' as const } : {}),
      optIns,
      capture: record,
    });
    busy = false;
    progress = null;
    if (!r.ok) {
      message = r.error;
      return;
    }
    message = '';
    if (r.value.opened) onopened();
  }

  async function planWrite(): Promise<void> {
    busy = true;
    progress = null;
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
    progress = null;
    writeMessage = '';
    written = null;
    const r = await writeToRadio(platform, plan, typed, onProgress);
    busy = false;
    progress = null;
    // a plan is single use: whatever came back, the user plans again for the next attempt
    plan = null;
    typed = '';
    if (r.ok) {
      written = r.value;
      writeMessage = describeWriteResult(r.value);
    } else writeMessage = r.error;
  }

  async function save(): Promise<void> {
    await saveLastImage(platform, session);
  }

  async function saveRecording(): Promise<void> {
    await saveLastRecording(platform, session);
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
      {#if detected}
        <span>Radio: <strong>{detected.name}</strong> <span class="muted">(from the port)</span></span>
      {:else}
        <label>
          Radio
          <select bind:value={manualRadio}>
            <option value="ftx1">FTX-1</option>
            <option value="ft3185">FT-3185</option>
          </select>
        </label>
      {/if}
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
    {#each readHints as hint (hint)}<p class="operator-hint" role="note">{hint}</p>{/each}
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
          {#each writeHints as hint (hint)}<p class="operator-hint" role="note">{hint}</p>{/each}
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
  {#if progress}
    <div class="progress-row" role="group" aria-label="Progress">
      <label for="radio-progress">{progress.label}</label>
      {#if progress.percent !== null}
        <progress id="radio-progress" value={progress.value} max={progress.max}>{progress.percent} %</progress>
        <span class="progress-percent">{progress.percent} %</span>
      {:else}
        <progress id="radio-progress"></progress>
      {/if}
    </div>
  {/if}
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
