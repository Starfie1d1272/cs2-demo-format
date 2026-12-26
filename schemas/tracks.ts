import {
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
  type ReplayPlayerTrack,
  type DuelPlayerTrack,
  type ReplayProjectile,
  type ReplayRound,
  type Replay,
  type Duels,
  type PlayerRow,
  type Shots,
  type ShotTrack,
} from './index.js';

type PlayerTrack = ReplayPlayerTrack | DuelPlayerTrack;
type Grid = Pick<ReplayRound, 'startTick' | 'tickStep' | 'frameCount'>;
type Scales = Shots['meta'];

function absolute(values: number[], scale: number, angle = false) {
  const out = decodeDelta(values);
  if (scale !== 1)
    for (let i = 0; i < out.length; i++) out[i] = angle ? out[i] / scale : out[i] * scale;
  return out;
}

function position(track: Pick<PlayerTrack, 'x' | 'y' | 'z'>, scale: number) {
  return { x: absolute(track.x, scale), y: absolute(track.y, scale), z: absolute(track.z, scale) };
}

function aim(track: PlayerTrack | ShotTrack, meta: Scales) {
  return {
    ...position(track, meta.coordScale),
    yaw: absolute(track.yaw, meta.angleScale, true),
    pitch: absolute(track.pitch, meta.angleScale, true),
  };
}

function resolve<T>(rows: readonly T[], index: number): T {
  const row = rows[index];
  if (row === undefined) throw new RangeError(`Invalid reference index: ${index}`);
  return row;
}
function dictionary(dict: string[], ids: number[]) {
  return ids.map((id) => (id === -1 ? null : resolve(dict, id)));
}

/** Combat flags are optional for legacy duel and shot tracks. */
function posture(flags: number) {
  return {
    isScoped: !!(flags & FLAG_IS_SCOPED),
    isWalking: !!(flags & FLAG_IS_WALKING),
    isAirborne: !!(flags & FLAG_IS_AIRBORNE),
    isDucking: !!(flags & FLAG_IS_DUCKING),
    isInReload: !!(flags & FLAG_IS_IN_RELOAD),
  };
}

export function decodePosture(flags: number | undefined) {
  return flags === undefined ? null : posture(flags);
}

export function decodeReplayFlags(flags: number) {
  return {
    alive: !!(flags & FLAG_ALIVE),
    hasBomb: !!(flags & FLAG_HAS_BOMB),
    hasDefuseKit: !!(flags & FLAG_HAS_DEFUSE_KIT),
    hasHelmet: !!(flags & FLAG_HAS_HELMET),
    ...posture(flags),
  };
}

/** Absolute columns for round/window caches. Flash remains in tenths of a second. */
export function decodeTrackColumns(track: PlayerTrack, meta: Scales) {
  return {
    playerIndex: track.playerIndex,
    ...aim(track, meta),
    hp: track.hp,
    flash: track.flash,
    flags: track.flags,
  };
}

/** An absolute column view, without one object per frame. */
export function decodeReplayTrack(
  track: ReplayPlayerTrack,
  replay: Replay,
  players: readonly PlayerRow[],
) {
  return {
    ...decodeTrackColumns(track, replay.meta),
    player: resolve(players, track.playerIndex),
    flags: track.flags,
    armor: track.armor,
    ammo: track.ammo,
    grenades: track.grenades,
    money: decodeDelta(track.money),
    equipValue: decodeDelta(track.equipValue),
    weapon: dictionary(replay.weaponDict, track.weapon),
    place: dictionary(replay.placeDict, track.place),
  };
}

export function decodeDuelTrack(
  track: DuelPlayerTrack,
  duels: Duels,
  players: readonly PlayerRow[],
) {
  return { ...decodeTrackColumns(track, duels.meta), player: resolve(players, track.playerIndex) };
}

export function decodeShotTrack(track: ShotTrack, shots: Shots, players: readonly PlayerRow[]) {
  return {
    ...track,
    ...aim(track, shots.meta),
    player: resolve(players, track.playerIndex),
    tick: decodeDelta(track.tick),
    weapon: dictionary(shots.weaponDict, track.weapon),
    accuracyPenalty: track.accuracyPenalty?.map((n) => n / 1000),
  };
}

export function decodeProjectile(
  track: ReplayProjectile,
  round: Pick<Grid, 'tickStep'>,
  replay: Replay,
  players: readonly PlayerRow[],
) {
  return {
    ...track,
    ...position(track, replay.meta.coordScale),
    tickStep: round.tickStep,
    thrower: track.throwerIndex === null ? null : resolve(players, track.throwerIndex),
  };
}

/** Absolute per-frame values decoded from a replay player track. */
export interface DecodedTrackFrame {
  tick: number;
  /** game units (coordScale applied) */
  x: number;
  y: number;
  z: number;
  /** degrees (angleScale applied) */
  yaw: number;
  pitch: number;
  hp: number;
  flash: number;
}

/**
 * Decode a replay or duels player track into absolute per-frame values.
 * Applies delta decoding plus coordScale/angleScale from the stream meta.
 */
export function decodeTrackFrames(
  track: PlayerTrack,
  round: Grid,
  meta: Scales,
): DecodedTrackFrame[] {
  const { x, y, z, yaw, pitch } = decodeTrackColumns(track, meta);
  const out: DecodedTrackFrame[] = [];
  for (let i = 0; i < round.frameCount; i++) {
    out.push({
      tick: round.startTick + i * round.tickStep,
      x: x[i],
      y: y[i],
      z: z[i],
      yaw: yaw[i],
      pitch: pitch[i],
      hp: track.hp[i],
      flash: track.flash[i] / 10,
    });
  }
  return out;
}
