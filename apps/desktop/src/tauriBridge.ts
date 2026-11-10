// The one module that imports @tauri-apps/api: the real bridge to the Rust side.
import { Channel, invoke } from '@tauri-apps/api/core';
import type { Bridge } from './desktopPlatform.ts';

export const tauriBridge: Bridge = {
  invoke: (command, args) => invoke(command, args),
  channel<T>(onMessage: (message: T) => void) {
    const channel = new Channel<T>();
    channel.onmessage = onMessage;
    return channel;
  },
};
