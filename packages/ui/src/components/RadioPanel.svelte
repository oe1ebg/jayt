<script lang="ts">
  import { untrack } from 'svelte';
  import type { ClassifiedPort, RadioKey } from 'jayt';
  import type { Platform, ProgressAction } from '../platform.js';
  import {
    chooseBackupFolder,
    chosenPort,
    describePlan,
    downloadBackupFile,
    flowBackup,
    flowPlan,
    flowReadiness,
    flowTyped,
    hasWriteFlow,
    identifyRadio,
    offeredPorts,
    operatorHints,
    planImageWrite,
    planOperatorHints,
    progressView,
    radioOfPort,
    READ_PLANS,
    exKeyChoices,
    filterExKeys,
    readIntoSession,
    readOptIns,
    readPlanInfo,
    saveLastImage,
    saveLastRecording,
    writeFlowTransition,
    writeToRadio,
    writeUnavailableState,
  } from '../radio.js';
  import type { Identity, ProgressView, ReadPlan, WriteFlowEvent, WriteFlowState } from '../radio.js';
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
  // the read plan (FTX-1 only) and the EX keys to read one by one; the spec gates both, this panel only passes the choice on
  let readPlan = $state<ReadPlan>('rt');
  const planInfo = $derived(readPlanInfo(readPlan));
  let exSelected: string[] = $state([]);
  let exFilter = $state('');
  const exChoices = $derived(exKeyChoices(radio));
  const exFiltered = $derived(filterExKeys(exChoices, exFilter));
  // a long menu is cut to this many rows; the filter reaches the rest
  const EX_VISIBLE_CAP = 50;
  const exShown = $derived(exFiltered.slice(0, EX_VISIBLE_CAP));
  const exMore = $derived(exFiltered.length - EX_VISIBLE_CAP);
  const nothingToRead = $derived(readPlan === 'none' && exSelected.length === 0 && optIns.length === 0);
  // the last read lives in the session: this panel is unmounted whenever another tab is shown
  let last = $state<LastRead | null>(untrack(() => session.lastRead.get()));
  $effect(() => session.lastRead.subscribe((v) => (last = v)));
  const image = $derived(last?.image ?? null);
  const capture = $derived(last?.capture ?? null);
  const captureNote = $derived(last?.captureNote ?? '');
  const readHints = $derived(operatorHints(radio, 'read'));

  // the write flow (desktop only): plan an image, choose the backup folder, type the radio's name, write
  const writeFlow = $derived(hasWriteFlow(platform));
  // the state of the flow (radio.ts): plan shown, typed confirmation, backup download, writing, verified, failed, refused
  let flow: WriteFlowState | null = $state(null);
  let writeMessage = $state('');
  // a radio host without the write flow (the web tool) shows the refused state instead of hiding the section
  const unavailableWrite = $derived(writeUnavailableState(platform));
  const plan = $derived(flowPlan(flow));
  const typed = $derived(flowTyped(flow));
  const backup = $derived(flowBackup(flow));
  const folderStep = $derived(typeof platform.radio?.chooseBackupDir === 'function');
  const readiness = $derived(flowReadiness(flow, busy));
  const writeHints = $derived(planOperatorHints(plan));
  const onProgress = (_text: string, action: ProgressAction): void => {
    progress = progressView(action);
  };
  const step = (event: WriteFlowEvent): void => {
    flow = writeFlowTransition(flow, event);
  };

  $effect(() => {
    // a choice that does not exist for the radio shown (the FT-3185 has none) is not kept
    const keys = new Set(optInChoices.map((o) => o.key));
    if (optIns.some((k) => !keys.has(k))) optIns = optIns.filter((k) => keys.has(k));
  });

  $effect(() => {
    // the plan and the EX keys exist for the FTX-1 only: the FT-3185 shows neither and keeps no choice of them
    if (radio !== 'ftx1') {
      if (readPlan !== 'rt') readPlan = 'rt';
      if (exSelected.length > 0) exSelected = [];
      if (exFilter !== '') exFilter = '';
    }
  });

  function toggle(key: string, on: boolean): void {
    optIns = on ? [...optIns.filter((k) => k !== key), key] : optIns.filter((k) => k !== key);
  }

  function toggleEx(key: string, on: boolean): void {
    exSelected = on ? [...exSelected.filter((k) => k !== key), key] : exSelected.filter((k) => k !== key);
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
      ...(radio === 'ftx1' && readPlan !== 'rt' ? { plan: readPlan } : {}),
      ...(radio === 'ftx1' && exSelected.length > 0 ? { exKeys: [...exSelected] } : {}),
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
    const r = await planImageWrite(platform, port);
    busy = false;
    if (!r.ok) {
      flow = null;
      writeMessage = r.error;
    } else if (r.value) step({ type: 'planned', plan: r.value });
  }

  async function chooseBackup(): Promise<void> {
    const r = await chooseBackupFolder(platform);
    if (!r.ok) writeMessage = r.error;
    else if (r.value) {
      step({ type: 'backup-done', backup: r.value });
      writeMessage = '';
    }
  }

  async function downloadBackup(): Promise<void> {
    if (!plan) return;
    writeMessage = '';
    step({ type: 'backup-start' });
    busy = true;
    const r = await downloadBackupFile(platform, plan);
    busy = false;
    if (r.ok && r.value) step({ type: 'backup-done', backup: r.value });
    else {
      step({ type: 'backup-failed' });
      if (!r.ok) writeMessage = r.error;
    }
  }

  async function writeRadio(): Promise<void> {
    const current = plan;
    const text = typed;
    if (!current || !readiness.ready) return;
    const before = flow;
    step({ type: 'start' });
    if (flow === before) return;
    busy = true;
    progress = null;
    writeMessage = '';
    const r = await writeToRadio(platform, current, text, (t, action) => {
      onProgress(t, action);
      step({ type: 'progress', text: t, progress: progressView(action).percent });
    });
    busy = false;
    progress = null;
    // a plan is single use: whatever came back, the state is an ending and the user plans again for the next attempt
    step(r.ok ? { type: 'result', result: r.value } : { type: 'rejected', message: r.error });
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
    {#if radio === 'ftx1'}
      <div class="row wrap" role="radiogroup" aria-label="Read plan">
        {#each READ_PLANS as p (p.id)}
          <label title={p.meaning}>
            <input type="radio" name="read-plan" value={p.id} checked={readPlan === p.id} onchange={() => (readPlan = p.id)} disabled={busy || !port} />
            {p.label}
          </label>
        {/each}
      </div>
      <p class="muted">{planInfo.label}: {planInfo.meaning}</p>
      <!-- the fixed text stands in for the spec: protocol_ftx1.json only describes the plan; openspec/notes.md, entry 2026-11-08, open point (2) -->
      {#if readPlan === 'adms'}
        <p class="muted" role="note">No recorded transcript covers the ADMS channels plan yet.</p>
      {/if}
      {#if nothingToRead}
        <p class="muted" role="note">Nothing will be read: no image, no EX key and no extra read is selected.</p>
      {/if}
      <label>
        EX key filter
        <input type="text" bind:value={exFilter} disabled={busy || !port} autocomplete="off" spellcheck="false" />
      </label>
      <div class="row wrap">
        <span>{exSelected.length} selected</span>
        <button type="button" onclick={() => (exSelected = [])} disabled={busy || !port || exSelected.length === 0}>Clear</button>
      </div>
      <div role="group" aria-label="EX keys" style="max-height: 12rem; overflow-y: auto">
        {#each exShown as c (c.key)}
          <label style="display: block">
            <input type="checkbox" checked={exSelected.includes(c.key)} onchange={(e) => toggleEx(c.key, e.currentTarget.checked)} disabled={busy || !port} />
            {c.key} {c.name}
          </label>
        {/each}
      </div>
      {#if exMore > 0}<p class="muted">{exMore} more, refine the filter</p>{/if}
    {/if}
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
        {#if folderStep}
          <button type="button" onclick={chooseBackup} disabled={busy}>Choose backup folder…</button>
        {:else}
          <button type="button" onclick={downloadBackup} disabled={busy || !plan || flow?.kind === 'writing'}>Download backup…</button>
        {/if}
      </div>
      {#if backup}<p class="muted">{folderStep ? 'Backup folder' : 'Backup downloaded'}: {backup}</p>{/if}
      {#if flow?.kind === 'backup-download'}<p role="status">Providing the backup…</p>{/if}
      {#if plan}
        <dl class="facts">
          {#each describePlan(plan) as [label, value] (label)}<dt>{label}</dt><dd>{value}</dd>{/each}
        </dl>
      {/if}
      {#if flow && (flow.kind === 'plan-shown' || flow.kind === 'typed-confirmation' || flow.kind === 'backup-download' || flow.kind === 'writing')}
        <ol class="muted">
          {#each flow.plan.steps as planStep (planStep)}<li>{planStep}</li>{/each}
        </ol>
        {#each writeHints as hint (hint)}<p class="operator-hint" role="note">{hint}</p>{/each}
        {#if !flow.plan.liveWritesEnabled}
          <p role="status">
            Live writes to a radio are not enabled in this build: pressing Write ends with a refusal, and nothing is opened or sent.
            Use your existing tools to change the radio.
          </p>
        {/if}
        <div class="row wrap">
          <label>
            Type {flow.plan.confirmation} to confirm
            <input
              type="text"
              value={typed}
              oninput={(e) => step({ type: 'type', text: e.currentTarget.value })}
              disabled={busy}
              autocomplete="off"
              spellcheck="false"
            />
          </label>
          <button type="button" class="primary" onclick={writeRadio} disabled={!readiness.ready}>Write to radio</button>
        </div>
        {#if !readiness.ready}<p class="muted">Still needed: {readiness.missing}.</p>{/if}
      {/if}
      {#if flow?.kind === 'writing'}
        <div class="progress-row" role="group" aria-label="Write progress">
          <label for="write-progress">{flow.text || 'write: starting'}</label>
          {#if flow.progress !== null}
            <progress id="write-progress" value={flow.progress} max="100">{flow.progress} %</progress>
            <span class="progress-percent">{flow.progress} %</span>
          {:else}
            <progress id="write-progress"></progress>
          {/if}
        </div>
      {/if}
      {#if flow?.kind === 'verified'}
        <p role="status">{flow.message}</p>
        <p class="muted">Frames: {flow.result.frames}.</p>
      {/if}
      {#if flow?.kind === 'failed'}
        <p class="error-text" role="alert">{flow.message}</p>
        {#if flow.result}<p class="muted">Frames: {flow.result.frames}.</p>{/if}
      {/if}
      {#if flow?.kind === 'refused'}<p class="error-text" role="alert">{flow.message}</p>{/if}
      {#if writeMessage}<p class="error-text" role="alert">{writeMessage}</p>{/if}
    {:else if unavailableWrite?.kind === 'refused'}
      <h2>Write an image to the radio</h2>
      <p class="error-text" role="alert">{unavailableWrite.message}</p>
    {/if}
  {/if}
  {#if progress && flow?.kind !== 'writing'}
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
