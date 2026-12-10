/**
 * Tracks active media inspection requests using monotonic sequence IDs and AbortControllers
 * so rapid URL edits or out-of-order network responses cannot display stale metadata.
 */
export interface InspectHandle {
  seq: number;
  url: string;
  forcePlaylist: boolean;
  signal: AbortSignal;
}

export class InspectCoordinator {
  private seq = 0;
  private activeAbort: AbortController | null = null;

  /**
   * Abort any in-flight inspection request and start a fresh request handle.
   */
  begin(rawUrl: string, forcePlaylist: boolean): InspectHandle {
    this.seq += 1;
    if (this.activeAbort) {
      this.activeAbort.abort();
    }
    const controller = new AbortController();
    this.activeAbort = controller;
    return {
      seq: this.seq,
      url: rawUrl.trim(),
      forcePlaylist,
      signal: controller.signal,
    };
  }

  /**
   * Invalidate the current inspection cycle when the user edits the URL or toggles playlist mode.
   */
  invalidate(): void {
    this.seq += 1;
    if (this.activeAbort) {
      this.activeAbort.abort();
      this.activeAbort = null;
    }
  }

  /**
   * Return true only if `handle` is still the latest issued request AND matches current UI state.
   */
  isCurrent(handle: InspectHandle, currentUrl: string, currentForcePlaylist: boolean): boolean {
    if (handle.seq !== this.seq) {
      return false;
    }
    if (handle.signal.aborted) {
      return false;
    }
    return handle.url === currentUrl.trim() && handle.forcePlaylist === currentForcePlaylist;
  }

  currentSeq(): number {
    return this.seq;
  }
}

export function isAbortError(err: unknown): boolean {
  return (
    typeof err === "object" &&
    err !== null &&
    "name" in err &&
    (err as { name?: string }).name === "AbortError"
  );
}
