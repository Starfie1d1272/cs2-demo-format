import JSZip from 'jszip';
import { createDemoModel, type DemoModel, type StreamStates } from '../schemas/model/index.js';
import {
  consumerManifestSchema,
  demoFileKeys,
  isRequiredFile,
  parseDemoFile,
  type ConsumerManifest,
  type DemoFileKey,
  type DemoFiles,
} from '../schemas/consumer.js';

export * from '../schemas/tracks.js';
export type { ConsumerManifest, DemoFileKey, DemoFiles } from '../schemas/consumer.js';
export {
  decodeDelta,
  FLAG_ALIVE,
  FLAG_HAS_BOMB,
  FLAG_HAS_DEFUSE_KIT,
  FLAG_HAS_HELMET,
  FLAG_IS_SCOPED,
  FLAG_IS_WALKING,
  FLAG_IS_AIRBORNE,
  FLAG_IS_DUCKING,
  FLAG_IS_IN_RELOAD,
} from '../schemas/index.js';

export interface ParsedDemoPackage {
  manifest: ConsumerManifest;
  files: DemoFiles;
}
export class DemoReadError extends Error {
  constructor(
    readonly key: DemoFileKey | 'manifest',
    readonly phase: 'missing' | 'read' | 'parse' | 'validate',
    readonly cause?: unknown,
  ) {
    super(`Demo package ${key}: ${phase}`);
    this.name = 'DemoReadError';
  }
}

async function readEntry<T>(
  entry: JSZip.JSZipObject | null,
  key: DemoFileKey | 'manifest',
  validate: (raw: unknown) => T,
) {
  if (!entry) throw new DemoReadError(key, 'missing');
  let phase: 'read' | 'parse' | 'validate' = 'read';
  try {
    const text = await entry.async('text');
    phase = 'parse';
    const raw: unknown = JSON.parse(text);
    phase = 'validate';
    return validate(raw);
  } catch (error) {
    throw new DemoReadError(key, phase, error);
  }
}

export interface OpenDemoPackage {
  readonly manifest: ConsumerManifest;
  status(key: DemoFileKey): 'missing' | 'unloaded' | 'loaded' | 'failed';
  read<K extends DemoFileKey>(key: K): Promise<DemoFiles[K]>;
  readAll(): Promise<ParsedDemoPackage>;
  readModel(keys?: readonly DemoFileKey[]): Promise<DemoModel>;
}

/**
 * Read only the manifest and check required ZIP entries. Each known stream
 * inflates on first access. A declared but absent entry fails on read, while
 * an undeclared optional stream returns undefined. Unknown files are ignored.
 */
export async function openDemoPackage(buffer: Uint8Array | ArrayBuffer): Promise<OpenDemoPackage> {
  const zip = await JSZip.loadAsync(buffer);
  const manifest = await readEntry(zip.file('manifest.json'), 'manifest', (raw) =>
    consumerManifestSchema.parse(raw),
  );
  const entries = new Map<DemoFileKey, JSZip.JSZipObject | null>();
  const states = new Map<DemoFileKey, ReturnType<OpenDemoPackage['status']>>();
  const cache = new Map<DemoFileKey, Promise<unknown>>();
  for (const key of demoFileKeys) {
    const path = manifest.files[key];
    const entry = path ? zip.file(path) : null;
    if (!entry && isRequiredFile(key)) throw new DemoReadError(key, 'missing');
    if (path) entries.set(key, entry);
    states.set(key, entry ? 'unloaded' : 'missing');
  }
  function status(key: DemoFileKey) {
    const state = states.get(key);
    if (!state) throw new Error(`Unknown demo file key: ${key}`);
    return state;
  }
  async function read<K extends DemoFileKey>(key: K): Promise<DemoFiles[K]> {
    status(key);
    const entry = entries.get(key);
    if (entry === undefined) return undefined as DemoFiles[K];
    let pending = cache.get(key);
    if (!pending) {
      pending = readEntry(entry, key, (raw) => parseDemoFile(key, raw)).then(
        (value) => {
          states.set(key, 'loaded');
          return value;
        },
        (error) => {
          if (entry) states.set(key, 'failed');
          throw error;
        },
      );
      cache.set(key, pending);
    }
    return pending as Promise<DemoFiles[K]>;
  }
  async function readAll() {
    const files: Partial<DemoFiles> = {};
    for (const key of entries.keys()) Object.assign(files, { [key]: await read(key) });
    return { manifest, files: files as DemoFiles };
  }
  async function readModel(keys: readonly DemoFileKey[] = demoFileKeys) {
    const files: Partial<DemoFiles> = {};
    const states: StreamStates = {};
    for (const key of demoFileKeys)
      if (status(key) === 'missing') states[key] = { state: 'missing' };
    for (const key of new Set(keys)) {
      try {
        const value = await read(key);
        if (value !== undefined) Object.assign(files, { [key]: value });
      } catch (error) {
        states[key] = { state: status(key) === 'missing' ? 'missing' : 'failed', error };
      }
    }
    return createDemoModel(manifest, files, states);
  }
  return { manifest, status, read, readAll, readModel };
}

/** Backwards-compatible strict full read of every known declared entry. */
export async function parseDemoPackage(
  buffer: Uint8Array | ArrayBuffer,
): Promise<ParsedDemoPackage> {
  return (await openDemoPackage(buffer)).readAll();
}

/** Strict full read, preserving all official values and exposing model queries. */
export async function parseDemoModel(buffer: Uint8Array | ArrayBuffer): Promise<DemoModel> {
  const { manifest, files } = await parseDemoPackage(buffer);
  return createDemoModel(manifest, files);
}
