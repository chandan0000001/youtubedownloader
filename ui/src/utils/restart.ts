export async function restartAndReconnect(options: {
  previousVersion: string;
  expectedVersion?: string | null;
  request: (signal: AbortSignal) => Promise<unknown>;
  probe: (signal: AbortSignal) => Promise<{ version: string; restart_required?: boolean }>;
  pause?: () => Promise<void>;
  attempts?: number;
}): Promise<void> {
  await options.request(AbortSignal.timeout(10000));
  const count = Math.max(1, Math.min(options.attempts ?? 20, 20));
  for (let attempt = 0; attempt < count; attempt++) {
    await (options.pause?.() ?? new Promise(resolve => setTimeout(resolve, 1000)));
    try {
      const next = await options.probe(AbortSignal.timeout(2000));
      const activated = next.version !== options.previousVersion || next.restart_required === false;
      if (activated && (!options.expectedVersion || next.version === options.expectedVersion)) return;
    } catch { /* A temporarily absent listener is expected during handoff. */ }
  }
  throw new Error("ProTube has not reconnected. Run protube manually on the same port, then reload.");
}
