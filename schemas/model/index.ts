import {
  demoFileKeys,
  type ConsumerManifest,
  type DemoFiles,
  type DemoFileKey,
} from '../consumer.js';
import {
  decodeReplayTrack,
  decodeShotTrack,
  decodeDuelTrack,
  decodeProjectile,
  decodeReplayFlags,
  decodePosture,
} from '../tracks.js';
import type { BombRow, RoundRow, PlayerEconomyRow, PlayerStatsRow, PlayerRow } from '../index.js';
import { checkReferences } from './references.js';
export { invalidOptionalPlayerReference } from './references.js';

export type StreamState<T> =
  | { state: 'loaded'; value: NonNullable<T> }
  | { state: 'missing' | 'unloaded' | 'failed'; error?: unknown };
export type StreamStates = Partial<
  Record<DemoFileKey, Exclude<StreamState<never>, { state: 'loaded' }>>
>;
export type TeamKey = PlayerRow['teamKey'];
export type ModelIssue = { key: DemoFileKey; code: string; path: string; message: string };
export const eventKeys = ['kills', 'damages', 'blinds', 'bombs', 'grenades', 'clutches'] as const;
export type EventKey = (typeof eventKeys)[number];
export type DemoEvent<K extends EventKey = EventKey> = {
  [P in K]: { key: P; index: number; roundNumber: number; tick: number; row: DemoFiles[P][number] };
}[K];

function group<T extends { roundNumber: number }>(rows: readonly T[] | undefined) {
  const result = new Map<number, T[]>();
  for (const row of rows ?? []) {
    const existing = result.get(row.roundNumber);
    if (existing) existing.push(row);
    else result.set(row.roundNumber, [row]);
  }
  return result;
}

function byPlayer<T extends { playerIndex: number }>(rows: readonly T[] | undefined) {
  const result = new Map<number, T>();
  for (const row of rows ?? []) if (!result.has(row.playerIndex)) result.set(row.playerIndex, row);
  return result;
}

export function selectRoundBombLifecycle(events: readonly BombRow[], maxPlantTick?: number) {
  const sorted = [...events].sort((a, b) => a.tick - b.tick);
  const plantIndex = sorted.findIndex(
    (e) => e.type === 'planted' && (maxPlantTick === undefined || e.tick <= maxPlantTick),
  );
  if (plantIndex < 0) return null;
  const plant = sorted[plantIndex];
  const resolution = sorted
    .slice(plantIndex + 1)
    .find(
      (e) => (e.type === 'defused' || e.type === 'exploded') && e.roundNumber === plant.roundNumber,
    );
  return {
    plant,
    defuseTick: resolution?.type === 'defused' ? resolution.tick : null,
    explodeTick: resolution?.type === 'exploded' ? resolution.tick : null,
  };
}

export interface EventWindow {
  startTick: number;
  freezeEndTick: number;
  resultTick: number;
  /** Last tick in the event window, inclusive. */
  endTick: number;
  endExclusive: number;
  nextStartTick?: number;
}

export function containsTick(window: EventWindow, tick: number, allowFreeze = false) {
  return (
    tick >= (allowFreeze ? window.startTick : window.freezeEndTick) && tick < window.endExclusive
  );
}
export function frameTick(
  grid: { startTick: number; tickStep: number; frameCount: number },
  index: number,
) {
  return Number.isInteger(index) && index >= 0 && index < grid.frameCount
    ? grid.startTick + index * grid.tickStep
    : undefined;
}

/** Shared roster and chronological round index, independent of materialized streams. */
export function createPlayerRoundIndex(
  players: readonly PlayerRow[],
  roundRows: readonly RoundRow[],
) {
  const steamIds = new Map<string, number>();
  players.forEach((player, index) => {
    if (!steamIds.has(player.steamId64)) steamIds.set(player.steamId64, index);
  });
  const rounds = new Map<number, RoundRow>();
  const windows = new Map<number, EventWindow>();
  const chronological = [...roundRows].sort((a, b) => a.startTick - b.startTick);
  chronological.forEach((row, i) => {
    if (rounds.has(row.roundNumber)) return;
    rounds.set(row.roundNumber, row);
    const endExclusive = chronological[i + 1]?.startTick ?? row.endTick + 1;
    windows.set(row.roundNumber, {
      startTick: row.startTick,
      freezeEndTick: row.freezeEndTick,
      resultTick: row.endTick,
      endTick: endExclusive - 1,
      endExclusive,
      nextStartTick: chronological[i + 1]?.startTick,
    });
  });
  function teamSideOf(teamKey: TeamKey, roundNumber: number) {
    const round = rounds.get(roundNumber);
    return round && (teamKey === 'teamA' ? round.teamASide : round.teamBSide);
  }
  return {
    player: (index: number): PlayerRow | undefined => players[index],
    indexOfSteamId: (steamId64: string) => steamIds.get(steamId64),
    round: (n: number) => rounds.get(n),
    teamSideOf,
    eventWindow: (n: number) => windows.get(n),
  };
}

/** A snapshot of already validated streams; the caller must not mutate input rows/columns. */
export function createDemoModel(
  manifest: ConsumerManifest,
  files: Readonly<Partial<DemoFiles>>,
  states: StreamStates = {},
) {
  function stream<K extends DemoFileKey>(key: K): StreamState<DemoFiles[K]> {
    const value = files[key];
    if (value !== undefined) return { state: 'loaded', value: value as NonNullable<DemoFiles[K]> };
    return states[key] ?? { state: manifest.files[key] ? 'unloaded' : 'missing' };
  }
  const players = files.players;
  const roster = createPlayerRoundIndex(players ?? [], files.rounds ?? []);
  const economies = new Map(
    [...group(files.playerEconomies)].map(([round, rows]) => [round, byPlayer(rows)]),
  );
  const stats = byPlayer(files.playerStats);
  const grids = new Map<number, NonNullable<DemoFiles['replay']>['rounds'][number]>();
  for (const grid of files.replay?.rounds ?? [])
    if (!grids.has(grid.roundNumber)) grids.set(grid.roundNumber, grid);
  const rawShotTracks = group(files.shots?.tracks);
  const weaponSpans = group(files.weapons);
  const shotTracks = new Map([...rawShotTracks].map(([round, rows]) => [round, byPlayer(rows)]));
  let eventIndex: Map<number, DemoEvent[]> | undefined;
  function events(roundNumber: number): readonly DemoEvent[] {
    if (!eventIndex) {
      const rows: DemoEvent[] = [];
      for (const key of eventKeys)
        files[key]?.forEach((row, index) => {
          rows.push({
            key,
            index,
            roundNumber: row.roundNumber,
            tick: 'tick' in row ? row.tick : row.effectTick,
            row,
          } as DemoEvent);
        });
      eventIndex = group(rows);
      // Stable source index within each stream; ties across streams have no source order.
      for (const list of eventIndex.values()) list.sort((a, b) => a.tick - b.tick);
    }
    return eventIndex.get(roundNumber) ?? [];
  }
  const hasPosture =
    manifest.schemaVersion === 'cs2-demo-format/3.1' ||
    manifest.schemaVersion === 'cs2-demo-format/3.2';
  function replayObservation(bits: number) {
    const flags = decodeReplayFlags(bits);
    const observed = flags.alive;
    const posture = observed && hasPosture;
    return {
      alive: observed,
      hasBomb: observed ? flags.hasBomb : null,
      hasDefuseKit: observed ? flags.hasDefuseKit : null,
      hasHelmet: posture ? flags.hasHelmet : null,
      isScoped: posture ? flags.isScoped : null,
      isWalking: posture ? flags.isWalking : null,
      isAirborne: posture ? flags.isAirborne : null,
      isDucking: posture ? flags.isDucking : null,
      isInReload: posture ? flags.isInReload : null,
    };
  }
  const model = {
    manifest,
    files,
    stream,
    hasPosture,
    ...roster,
    playerStats: (index: number): PlayerStatsRow | undefined => stats.get(index),
    playerEconomy: (n: number, index: number): PlayerEconomyRow | undefined =>
      economies.get(n)?.get(index),
    playerRound(n: number, index: number) {
      const player = players?.[index],
        round = roster.round(n);
      if (!player || !round) return undefined;
      return {
        player,
        round,
        side: roster.teamSideOf(player.teamKey, n)!,
        teamEconomy: player.teamKey === 'teamA' ? round.teamAEconomy : round.teamBEconomy,
        economy: economies.get(n)?.get(index),
      };
    },
    roundSeconds: (n: number, tick: number) => {
      const window = roster.eventWindow(n);
      return window && (tick - window.freezeEndTick) / manifest.tickrate;
    },
    events,
    shotTracks: (n: number) => rawShotTracks.get(n) ?? [],
    weaponSpans: (n: number) => weaponSpans.get(n) ?? [],
    roundEvents: <K extends EventKey>(n: number, key: K) =>
      events(n)
        .filter((e) => e.key === key)
        .sort((a, b) => a.index - b.index)
        .map((e) => e.row) as DemoFiles[K],
    replayRound: (n: number) => grids.get(n),
    replayTrack(n: number, index: number) {
      const track = grids.get(n)?.players.find((p) => p.playerIndex === index);
      if (!track || !files.replay || !players) return undefined;
      return decodeReplayTrack(track, files.replay, players);
    },
    shotTrack(n: number, index: number) {
      const track = shotTracks.get(n)?.get(index);
      if (!track || !files.shots || !players) return undefined;
      return decodeShotTrack(track, files.shots, players);
    },
    duelTrack(windowIndex: number, index: number) {
      const track = files.duels?.windows[windowIndex]?.players.find((p) => p.playerIndex === index);
      if (!track || !files.duels || !players) return undefined;
      return decodeDuelTrack(track, files.duels, players);
    },
    projectile(n: number, index: number) {
      const grid = grids.get(n),
        track = grid?.projectiles[index];
      if (!grid || !track || !files.replay || !players) return undefined;
      return decodeProjectile(track, grid, files.replay, players);
    },
    replayObservation,
    postureObservation: (flags: number | undefined) => (hasPosture ? decodePosture(flags) : null),
    issues: () => checkReferences(manifest, files, roster.eventWindow),
  };
  return model;
}
export type DemoModel = ReturnType<typeof createDemoModel>;
export { demoFileKeys };
export type { ConsumerManifest, DemoFiles, DemoFileKey };
