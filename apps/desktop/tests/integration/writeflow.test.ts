// Integration tier: the write section of the Radio tab over the desktop Platform, with a bridge that plays the Rust side as it
// is in this build (the Rust side itself is proved against the write transcripts in src-tauri/tests/replay_write.rs): the
// plan comes from write_plan, the folder from choose_backup_dir, the user types the radio's name, and `write` ends at the
// refusal "live writes are not enabled in this build". The user's steps run in the order of the tab; a wrong text never
// reaches the Rust side.
import { describe, expect, it } from 'vitest';
import {
  chooseBackupFolder,
  describePlan,
  hasWriteFlow,
  planImageWrite,
  writeReadiness,
  writeToRadio,
} from '@jayt/ui/logic';
import { createDesktopPlatform, type Bridge, type WritePlanOutcome } from '../../src/desktopPlatform.ts';

const REFUSAL =
  'live writes are not enabled in this build: the Rust write path is not allowed near a real radio ... Nothing was opened or sent; use your existing tools.';

const rawPlan: WritePlanOutcome = {
  status: 'dry_run',
  reason: null,
  details: { planned_blocks: 7 },
  radio: 'ftx1',
  model: 'FTX-1',
  port: '/dev/cu.example',
  file_name: 'radio.bin',
  target_format: 'ftx1_image',
  target_bytes: 4096,
  target_sha256: '00'.repeat(32),
  ranges: ['0x1000-0x1fff'],
  all_blocks: false,
  opt_ins: [],
  frames: 0,
  steps: ['read the radio', 'write the blocks that differ'],
  plan_id: 'jayt-plan-abc',
  valid_seconds: 600,
  confirmation: 'FTX-1',
  live_writes_enabled: false,
  note: 'n',
};

function rustSide() {
  const invoked: { command: string; args?: Record<string, unknown> }[] = [];
  const bridge: Bridge = {
    async invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
      invoked.push(args === undefined ? { command } : { command, args });
      if (command === 'write_plan') return rawPlan as T;
      if (command === 'choose_backup_dir') return '/home/user/backups' as T;
      if (command === 'write') throw new Error(REFUSAL);
      throw new Error(`unexpected command ${command}`);
    },
    channel<T>(onMessage: (m: T) => void) {
      return { send: (m: unknown) => onMessage(m as T) };
    },
  };
  return { bridge, invoked };
}

describe('the write section over the desktop Platform', () => {
  it('plans, takes the folder, waits for the typed name and ends at the refusal of this build', async () => {
    const { bridge, invoked } = rustSide();
    const platform = createDesktopPlatform(bridge);
    expect(hasWriteFlow(platform)).toBe(true);

    // 1. nothing can be written before there is a plan
    expect(writeReadiness(null, null, '', false).ready).toBe(false);
    const planned = await planImageWrite(platform, '/dev/cu.example');
    expect(planned.ok).toBe(true);
    if (!planned.ok || !planned.value) throw new Error('no plan');
    const plan = planned.value;
    expect(plan.liveWritesEnabled).toBe(false);
    expect(new Map(describePlan(plan)).get('Planned blocks')).toBe('7');
    expect(invoked.map((i) => i.command)).toEqual(['write_plan']);

    // 2. the folder, 3. the typed name
    expect(writeReadiness(plan, null, 'FTX-1', false).missing).toBe('choose the folder for the backup');
    const dir = await chooseBackupFolder(platform);
    expect(dir).toEqual({ ok: true, value: '/home/user/backups' });
    expect(writeReadiness(plan, '/home/user/backups', 'ftx1', false).ready).toBe(false);
    expect(writeReadiness(plan, '/home/user/backups', 'FTX-1', false).ready).toBe(true);

    // a wrong text never reaches Rust
    const wrong = await writeToRadio(platform, plan, 'ftx1');
    expect(wrong.ok).toBe(false);
    expect(invoked.map((i) => i.command)).toEqual(['write_plan', 'choose_backup_dir']);

    // the right text reaches Rust with the plan id and the text, and Rust refuses
    const lines: string[] = [];
    const refused = await writeToRadio(platform, plan, 'FTX-1', (t) => lines.push(t));
    expect(refused.ok).toBe(false);
    if (!refused.ok) expect(refused.error).toContain('live writes are not enabled in this build');
    const last = invoked[invoked.length - 1];
    expect(last?.command).toBe('write');
    expect((last?.args as { request: unknown }).request).toEqual({ plan_id: 'jayt-plan-abc', confirmation: 'FTX-1' });
    expect(lines).toEqual([]);
  });
});
