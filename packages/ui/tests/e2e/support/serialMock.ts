// The no-port WebSerial mock of the browser tier. It is installed with addInitScript, so it runs before any script of the page.
// It never offers a port and never opens one: requestPort() rejects as a cancelled dialog does (NotFoundError), getPorts()
// resolves to an empty list, and the event methods exist and do nothing. No test reaches a radio.

/** Runs inside the page (serialised by Playwright): it must not refer to anything outside its own body. */
export function installNoPortSerial(): void {
  const serial = {
    requestPort: (): Promise<never> => Promise.reject(new DOMException('No port selected by the user.', 'NotFoundError')),
    getPorts: (): Promise<never[]> => Promise.resolve([]),
    addEventListener: (): void => {},
    removeEventListener: (): void => {},
  };
  Object.defineProperty(navigator, 'serial', { value: serial, configurable: true });
}
