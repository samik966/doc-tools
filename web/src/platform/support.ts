/**
 * Browser features the tools rely on (some all, some only a few) that a browser able to run this
 * page's code (ES2022) may still lack, e.g. Safari before 16.4.
 * `ImageDecoder` is optional: the tools fall back to `createImageBitmap`.
 */
export function missingFeatures(scope: typeof globalThis = globalThis): string[] {
  const needed: [string, boolean][] = [
    ['WebAssembly', typeof scope.WebAssembly?.instantiateStreaming === 'function'],
    ['Web Workers', typeof scope.Worker === 'function'],
    ['OffscreenCanvas', typeof scope.OffscreenCanvas === 'function'],
    ['CompressionStream', typeof scope.CompressionStream === 'function'],
    ['createImageBitmap', typeof scope.createImageBitmap === 'function'],
  ];
  return needed.filter(([, ok]) => !ok).map(([name]) => name);
}
