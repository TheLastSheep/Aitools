/** Tracks which asynchronous response still belongs to the current input. */
export interface LatestRequest {
  begin(): () => boolean;
  invalidate(): void;
}

/**
 * Returns a request guard whose tickets expire when the input changes.
 * @example const isCurrent = createLatestRequest().begin();
 */
export function createLatestRequest(): LatestRequest {
  let generation = 0;
  return {
    begin() {
      const ticket = ++generation;
      return () => ticket === generation;
    },
    invalidate() {
      generation++;
    },
  };
}
