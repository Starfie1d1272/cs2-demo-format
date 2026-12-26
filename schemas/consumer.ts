/** Forward-compatible 3.x validation for both ZIP and plain JSON consumers. */
import { z } from 'zod';
import {
  SCHEMAS_BY_KEY,
  manifestSchema,
  grenadeTypeSchema,
  replayPlayerTrackSchema,
  type Manifest,
  type Replay,
  type Duels,
  type Shots,
} from './index.js';

export type DemoFileKey = keyof typeof SCHEMAS_BY_KEY;
export type DemoFiles = {
  [K in keyof Manifest['files']]: z.output<(typeof SCHEMAS_BY_KEY)[K]>;
};
export type ConsumerManifest = Omit<Manifest, 'schemaVersion' | 'files'> & {
  schemaVersion: `cs2-demo-format/3.${number}`;
  files: Manifest['files'] & Record<string, string | undefined>;
};

export const demoFileKeys = Object.freeze(Object.keys(SCHEMAS_BY_KEY) as DemoFileKey[]);
export function isRequiredFile(key: DemoFileKey): boolean {
  return !(manifestSchema.shape.files.shape[key] instanceof z.ZodOptional);
}

// Keep large frame columns by reference. Zod still validates and normalizes
// the small envelopes (including defaults), and strips unknown object fields.
const track = replayPlayerTrackSchema.shape;
const intColumns = new Set<z.ZodType>([track.x, track.hp, track.weapon]);
const inventory = track.grenades.unwrap().unwrap();
const grenades = new Set<string>(grenadeTypeSchema.options);
function every(value: unknown, valid: (entry: unknown) => boolean): boolean {
  if (!Array.isArray(value)) return false;
  // Array.every would silently accept holes in non-JSON input.
  for (let i = 0; i < value.length; i++) if (!valid(value[i])) return false;
  return true;
}

function consumerSchema(schema: z.ZodType): z.ZodType {
  if (intColumns.has(schema)) {
    const valid =
      schema === track.weapon
        ? (v: unknown) => Number.isSafeInteger(v) && (v as number) >= -1
        : Number.isSafeInteger;
    return z.custom((v) => every(v, valid), 'Invalid integer column');
  }
  if (schema === inventory) {
    return z.custom(
      (v) => every(v, (row) => every(row, (g) => typeof g === 'string' && grenades.has(g))),
      'Invalid grenade inventory',
    );
  }
  if (schema instanceof z.ZodObject) {
    return z.object(
      Object.fromEntries(
        Object.entries(schema.shape as Record<string, z.ZodType>).map(([k, v]) => [
          k,
          consumerSchema(v),
        ]),
      ),
    );
  }
  if (schema instanceof z.ZodArray) {
    // Retain array checks, notably the nonempty duel anchor constraint.
    return schema.clone({ ...schema.def, element: consumerSchema(schema.element as z.ZodType) });
  }
  if (schema instanceof z.ZodOptional)
    return consumerSchema(schema.unwrap() as z.ZodType).optional();
  if (schema instanceof z.ZodNullable)
    return consumerSchema(schema.unwrap() as z.ZodType).nullable();
  if (schema instanceof z.ZodDefault)
    return consumerSchema(schema.unwrap() as z.ZodType).default(schema.def.defaultValue);
  return schema;
}

export const consumerManifestSchema = (consumerSchema(manifestSchema) as z.ZodObject).extend({
  schemaVersion: z.string().regex(/^cs2-demo-format\/3\.\d+$/),
  files: (consumerSchema(manifestSchema.shape.files) as z.ZodObject).catchall(z.string().min(1)),
}) as unknown as z.ZodType<ConsumerManifest>;

const schemas = new Map(
  demoFileKeys.map((key) => [key, consumerSchema(SCHEMAS_BY_KEY[key])] as const),
);

function checkColumns(track: object, count: number, path: string) {
  for (const [name, values] of Object.entries(track)) {
    if (!Array.isArray(values) || (name === 'grenades' && values.length === 0)) continue;
    if (values.length !== count)
      throw new Error(`${path}.${name}: expected ${count} values, got ${values.length}`);
  }
}
function checkDict(ids: number[], dict: string[], path: string) {
  if (ids.some((i) => i >= dict.length)) throw new Error(`${path}: dictionary index out of range`);
}

function checkReplay(data: Replay) {
  data.rounds.forEach((round, i) => {
    round.players.forEach((p, j) => {
      const path = `replay.rounds[${i}].players[${j}]`;
      checkColumns(p, round.frameCount, path);
      checkDict(p.weapon, data.weaponDict, path + '.weapon');
      checkDict(p.place, data.placeDict, path + '.place');
    });
    round.projectiles.forEach((p, j) => {
      checkColumns(p, p.x.length, `replay.rounds[${i}].projectiles[${j}]`);
    });
  });
}

/** Use the same validation for direct JSON input as for each selected ZIP entry. */
export function parseDemoFile<K extends DemoFileKey>(
  key: K,
  value: unknown,
): NonNullable<DemoFiles[K]> {
  const schema = schemas.get(key);
  if (!schema) throw new Error(`Unknown demo file key: ${key}`);
  const data = schema.parse(value);
  if (key === 'replay') checkReplay(data as Replay);
  if (key === 'duels')
    (data as Duels).windows.forEach((w, i) => {
      w.players.forEach((p, j) => {
        checkColumns(p, w.frameCount, `duels.windows[${i}].players[${j}]`);
      });
    });
  if (key === 'shots') {
    const shots = data as Shots;
    shots.tracks.forEach((p, i) => {
      checkColumns(p, p.tick.length, `shots.tracks[${i}]`);
      checkDict(p.weapon, shots.weaponDict, `shots.tracks[${i}].weapon`);
    });
  }
  return data as NonNullable<DemoFiles[K]>;
}
export * from './tracks.js';
