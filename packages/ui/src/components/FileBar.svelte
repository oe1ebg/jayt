<script lang="ts">
  import { formatBytes } from '../format.js';
  import type { Session, SessionState } from '../session.js';

  interface Props {
    st: SessionState;
    session: Session;
    onopen: () => void;
  }
  let { st, session, onopen }: Props = $props();
</script>

<div class="filebar">
  <button type="button" class="primary" onclick={onopen}>Open…</button>
  {#if st.source}
    <span class="filename" title={st.source.name}>{st.source.name}</span>
    <span class="chip">{st.source.kind === 'file' ? (st.source.detected?.format ?? '') : 'radio document'}</span>
    <span class="chip">{session.radio ?? ''}</span>
    <span class="muted">{formatBytes(st.source.bytes.length)}</span>
    {#if st.dirty}<span class="chip dirty">edited</span>{/if}
    <span class="spacer"></span>
    <button type="button" onclick={() => session.undo()} disabled={!st.canUndo}>Undo</button>
    <button type="button" onclick={() => session.redo()} disabled={!st.canRedo}>Redo</button>
    <button type="button" onclick={() => session.revert()} disabled={!st.dirty}>Revert</button>
    <button type="button" onclick={() => session.close()}>Close</button>
  {/if}
</div>
