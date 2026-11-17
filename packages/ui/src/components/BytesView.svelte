<script lang="ts">
  import { BYTES_PER_ROW, KINDS, KIND_LABELS, PAGE_BYTES, hexRows, pageCount, strip } from '../bytemap.js';
  import { formatBytes, hex } from '../format.js';
  import type { Session, SessionState } from '../session.js';

  interface Props {
    st: SessionState;
    session: Session;
  }
  let { st, session }: Props = $props();

  // the map is computed from the opened file (st.source), not from the edits
  const mapResult = $derived(st.source ? session.byteMap() : null);
  const maps = $derived(mapResult && mapResult.ok ? mapResult.value : []);
  let spaceIndex = $state(0);
  const map = $derived(maps[spaceIndex] ?? maps[0] ?? null);
  let selected = $state(0);
  let page = $state(0);

  const seg = $derived(map ? (map.segments[selected] ?? map.segments[0]) : undefined);
  const pages = $derived(seg ? pageCount(seg.size) : 1);
  const rows = $derived(map && seg ? hexRows(map.bytes, map.segments, seg.offset + page * PAGE_BYTES, Math.min(PAGE_BYTES, seg.size - page * PAGE_BYTES)) : []);
  const cells = $derived(map ? strip(map.segments) : []);

  function pick(i: number): void {
    selected = i;
    page = 0;
  }

  function pickSpace(i: number): void {
    spaceIndex = i;
    pick(0);
  }
</script>

<section>
  <h2>Bytes</h2>
  {#if !st.source || st.source.kind !== 'file'}
    <p class="muted">A radio document has no bytes. Open a codeplug file to see its byte map.</p>
  {:else if !map}
    <p class="muted">The regions of this file could not be listed{mapResult && !mapResult.ok ? `: ${mapResult.error}` : ''}.</p>
  {:else}
    {#if maps.length > 1}
      <div class="row" role="group" aria-label="Byte maps">
        {#each maps as m, i (m.id)}
          <button type="button" class:primary={i === spaceIndex} onclick={() => pickSpace(i)}>{m.label} ({formatBytes(m.size)})</button>
        {/each}
      </div>
    {/if}
    <p>
      {formatBytes(map.coverage.total)}; <strong>{map.coverage.understood.toFixed(1)} %</strong> of the bytes are understood
      (every byte is tiled; the rest is listed as unknown). This is the file as opened; edits are not applied until you build a file.
    </p>

    <svg class="strip" viewBox="0 0 100 12" preserveAspectRatio="none" role="img" aria-label="Byte map of the file, to scale">
      <defs>
        <pattern id="hatch-unknown" width="1.6" height="1.6" patternUnits="userSpaceOnUse" patternTransform="rotate(45)">
          <rect width="1.6" height="1.6" fill="var(--c-unknown)" />
          <line x1="0" y1="0" x2="0" y2="1.6" stroke="var(--hatch)" stroke-width="0.5" />
        </pattern>
      </defs>
      {#each cells as c, i (i)}
        <rect
          x={c.left}
          y="0"
          width={c.width}
          height="12"
          fill={c.segment.kind === 'unknown' ? 'url(#hatch-unknown)' : `var(--c-${c.segment.kind})`}
          stroke="var(--stroke)"
          stroke-width="0.12"
          class:sel={i === selected}
          role="button"
          tabindex="-1"
          aria-label={`${c.segment.name}, ${c.segment.kind}`}
          onclick={() => pick(i)}
          onkeydown={() => undefined}
        >
          <title>{c.segment.name} ({c.segment.kind}), {hex(c.segment.offset)}, {c.segment.size} bytes</title>
        </rect>
      {/each}
    </svg>

    <table class="coverage">
      <caption>Coverage</caption>
      <thead><tr><th>Kind</th><th class="num">Bytes</th><th class="num">Share</th></tr></thead>
      <tbody>
        {#each map.coverage.rows as r (r.kind)}
          <tr>
            <td><span class={`swatch k-${r.kind}`}></span> {r.kind}</td>
            <td class="num">{r.bytes.toLocaleString('en')}</td>
            <td class="num">{r.share.toFixed(1)} %</td>
          </tr>
        {/each}
      </tbody>
    </table>
    <ul class="legend">
      {#each KINDS as k (k)}<li><span class={`swatch k-${k}`}></span> {KIND_LABELS[k]}</li>{/each}
    </ul>

    <div class="split">
      <div class="tablewrap regions">
        <table>
          <thead><tr><th>Region</th><th>Kind</th><th class="num">Offset</th><th class="num">Size</th></tr></thead>
          <tbody>
            {#each map.segments as s, i (i)}
              <tr class:selected={i === selected} onclick={() => pick(i)} tabindex="0" onkeydown={(e) => (e.key === 'Enter' || e.key === ' ') && pick(i)}>
                <td><span class={`swatch k-${s.kind}`}></span> {s.gap ? s.name : s.key}</td>
                <td>{s.kind}</td>
                <td class="num">{hex(s.offset)}</td>
                <td class="num">{s.size.toLocaleString('en')}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>

      {#if seg}
        <div class="hexwrap">
          <h3>{seg.gap ? seg.name : seg.key}</h3>
          <p class="muted">{seg.name} · {seg.kind} · {hex(seg.offset)} to {hex(seg.offset + seg.size - 1)}</p>
          {#if pages > 1}
            <div class="row">
              <button type="button" onclick={() => (page = Math.max(0, page - 1))} disabled={page === 0}>Previous</button>
              <span>page {page + 1} of {pages}</span>
              <button type="button" onclick={() => (page = Math.min(pages - 1, page + 1))} disabled={page >= pages - 1}>Next</button>
            </div>
          {/if}
          <!-- eslint-disable-next-line svelte/no-useless-mustaches -- {' '} keeps the space between bytes; Svelte trims literal whitespace at the end of an each block, which would change the hex dump -->
          <pre class="hex" aria-label="Hex dump of the region">{#each rows as r (r.offset)}<span class="off">{r.offset.toString(16).toUpperCase().padStart(6, '0')}</span>  {#each r.bytes as b (b.offset)}<span class={`k-${b.kind}-bg`}>{b.hex}</span>{' '}{/each}{'   '.repeat(BYTES_PER_ROW - r.bytes.length)} <span class="chars">{r.bytes.map((b) => b.char).join('')}</span>
{/each}</pre>
        </div>
      {/if}
    </div>
  {/if}
</section>
