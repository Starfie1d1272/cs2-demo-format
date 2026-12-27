import type { ConsumerManifest, DemoFiles, DemoFileKey } from '../consumer.js';
import type { EventWindow, ModelIssue } from './index.js';

type OptionalStreams = Pick<Partial<DemoFiles>, 'replay' | 'duels' | 'shots' | 'weapons'>;
function* optionalPlayerReferences(files: OptionalStreams) {
  for (const [i, g] of (files.replay?.rounds ?? []).entries()) {
    for (const [j, p] of g.players.entries())
      yield {
        key: 'replay' as const,
        path: `[${i}].players[${j}].playerIndex`,
        index: p.playerIndex,
      };
    for (const [j, p] of g.projectiles.entries())
      yield {
        key: 'replay' as const,
        path: `[${i}].projectiles[${j}].throwerIndex`,
        index: p.throwerIndex,
      };
  }
  for (const [i, g] of (files.duels?.windows ?? []).entries()) {
    for (const [j, p] of g.players.entries())
      yield {
        key: 'duels' as const,
        path: `[${i}].players[${j}].playerIndex`,
        index: p.playerIndex,
      };
    for (const [j, a] of g.anchors.entries()) {
      yield {
        key: 'duels' as const,
        path: `[${i}].anchors[${j}].attackerIndex`,
        index: a.attackerIndex,
      };
      yield {
        key: 'duels' as const,
        path: `[${i}].anchors[${j}].victimIndex`,
        index: a.victimIndex,
      };
    }
  }
  for (const [i, s] of (files.shots?.tracks ?? []).entries())
    yield { key: 'shots' as const, path: `tracks[${i}].playerIndex`, index: s.playerIndex };
  for (const [i, w] of (files.weapons ?? []).entries())
    yield {
      key: 'weapons' as const,
      path: `[${i}].previousOwnerIndex`,
      index: w.previousOwnerIndex,
    };
}
export function invalidOptionalPlayerReference(files: OptionalStreams, playerCount: number) {
  for (const ref of optionalPlayerReferences(files))
    if (ref.index !== null && (ref.index < 0 || ref.index >= playerCount)) return ref.key;
  return null;
}
/** Cross-stream only. Column shape, dictionaries and scalar validation belong to consumer.ts. */
export function checkReferences(
  manifest: ConsumerManifest,
  files: Readonly<Partial<DemoFiles>>,
  eventWindow: (n: number) => EventWindow | undefined,
): ModelIssue[] {
  const issues: ModelIssue[] = [];
  function issue(key: DemoFileKey, code: string, path: string, message: string) {
    issues.push({ key, code, path, message });
  }
  function player(key: DemoFileKey, path: string, index: number | null) {
    if (files.players && index !== null && !files.players[index])
      issue(key, 'unknown_player', path, `Unknown playerIndex ${index}`);
  }
  function round(key: DemoFileKey, path: string, n: number) {
    if (files.rounds && !eventWindow(n))
      issue(key, 'unknown_round', path, `Unknown roundNumber ${n}`);
    return eventWindow(n);
  }
  function tick(
    key: DemoFileKey,
    path: string,
    window: EventWindow | undefined,
    value: number,
    allowFreeze = false,
  ) {
    if (
      window &&
      (value < (allowFreeze ? window.startTick : window.freezeEndTick) ||
        value >= window.endExclusive)
    )
      issue(key, 'tick_outside_round', path, `Tick ${value} is outside the round window`);
  }
  function duplicate(
    key: DemoFileKey,
    path: string,
    seen: Set<string | number>,
    value: string | number,
  ) {
    if (seen.has(value)) issue(key, 'duplicate_identity', path, `Duplicate identity ${value}`);
    seen.add(value);
  }
  const steamIds = new Set<string | number>();
  files.players?.forEach((p, i) => {
    duplicate('players', `[${i}].steamId64`, steamIds, p.steamId64);
  });
  const rounds = new Set<string | number>();
  files.rounds?.forEach((r, i) => {
    const path = `[${i}]`;
    duplicate('rounds', path, rounds, r.roundNumber);
    if (r.startTick > r.freezeEndTick || r.freezeEndTick > r.endTick)
      issue('rounds', 'invalid_tick_order', path, 'Invalid round tick order');
    const nextStart = eventWindow(r.roundNumber)?.nextStartTick;
    if (nextStart !== undefined && r.endTick >= nextStart)
      issue(
        'rounds',
        'result_after_next_start',
        path,
        `Result tick ${r.endTick} reaches next round start ${nextStart}`,
      );
    if (
      r.teamASide === r.teamBSide ||
      r.winnerSide !== (r.winnerTeamKey === 'teamA' ? r.teamASide : r.teamBSide)
    )
      issue('rounds', 'side_mismatch', path, 'Round side mismatch');
  });
  if (files.match) {
    if (files.match.mapName !== manifest.mapName || files.match.tickrate !== manifest.tickrate)
      issue('match', 'manifest_mismatch', '', 'Map or tickrate differs from manifest');
    if (files.rounds) {
      const a = files.rounds.filter((r) => r.winnerTeamKey === 'teamA').length;
      if (a !== files.match.teamA.score || files.rounds.length - a !== files.match.teamB.score)
        issue('match', 'score_mismatch', '', 'Round winners differ from match score');
    }
  }
  for (const key of ['playerStats', 'playerEconomies'] as const) {
    const seen = new Set<string | number>();
    files[key]?.forEach((r, i) => {
      const path = `[${i}]`;
      player(key, path + '.playerIndex', r.playerIndex);
      if ('roundNumber' in r) {
        round(key, path + '.roundNumber', r.roundNumber);
        duplicate(key, path, seen, `${r.roundNumber}:${r.playerIndex}`);
      } else duplicate(key, path, seen, r.playerIndex);
    });
  }
  for (const key of [
    'kills',
    'damages',
    'blinds',
    'bombs',
    'grenades',
    'clutches',
    'weapons',
  ] as const) {
    files[key]?.forEach((r, i) => {
      const path = `[${i}]`;
      const window = round(key, path + '.roundNumber', r.roundNumber);
      for (const [field, value] of Object.entries(r))
        if (
          key !== 'weapons' &&
          field.endsWith('Index') &&
          (typeof value === 'number' || value === null)
        )
          player(key, path + '.' + field, value);
      if ('tick' in r) tick(key, path + '.tick', window, r.tick, key === 'damages');
      if ('throwTick' in r) {
        tick(key, path + '.throwTick', window, r.throwTick);
        tick(key, path + '.effectTick', window, r.effectTick);
      }
      if ('startTick' in r) {
        tick(key, path + '.startTick', window, r.startTick, true);
        tick(key, path + '.endTick', window, r.endTick, true);
        if (r.startTick > r.endTick)
          issue(key, 'invalid_tick_order', path, 'Weapon span end precedes start');
      }
    });
  }
  for (const key of ['replay', 'duels'] as const) {
    const stream = files[key];
    if (!stream) continue;
    if (stream.meta.tickrate !== manifest.tickrate)
      issue(key, 'tickrate_mismatch', 'meta.tickrate', 'Tickrate differs from manifest');
    const grids = 'rounds' in stream ? stream.rounds : stream.windows;
    const seenRounds = new Set<string | number>();
    grids.forEach((g, i) => {
      const path = `[${i}]`;
      const window = round(key, path + '.roundNumber', g.roundNumber);
      if (key === 'replay') duplicate(key, path, seenRounds, g.roundNumber);
      if (g.frameCount) {
        tick(key, path + '.startTick', window, g.startTick, key === 'duels');
        tick(
          key,
          path + '.lastTick',
          window,
          g.startTick + (g.frameCount - 1) * g.tickStep,
          key === 'duels',
        );
      }
      const seen = new Set<string | number>();
      g.players.forEach((p, j) => {
        const pp = path + `.players[${j}]`;
        duplicate(key, pp, seen, p.playerIndex);
      });
      if ('projectiles' in g)
        g.projectiles.forEach((p, j) => {
          const pp = path + `.projectiles[${j}]`;
          if (p.x.length) {
            tick(key, pp + '.startTick', window, p.startTick);
            tick(key, pp + '.lastTick', window, p.startTick + (p.x.length - 1) * g.tickStep);
          }
        });
      if ('anchors' in g)
        g.anchors.forEach((a, j) => {
          const pp = path + `.anchors[${j}]`;
          tick(key, pp + '.tick', window, a.tick, true);
        });
    });
  }
  const shotSeen = new Set<string | number>();
  files.shots?.tracks.forEach((s, i) => {
    const path = `tracks[${i}]`;
    const window = round('shots', path + '.roundNumber', s.roundNumber);
    duplicate('shots', path, shotSeen, `${s.roundNumber}:${s.playerIndex}`);
    let absolute = 0;
    s.tick.forEach((delta, j) => {
      absolute += delta;
      tick('shots', path + `.tick[${j}]`, window, absolute);
      if (j > 0 && delta < 0)
        issue(
          'shots',
          'invalid_tick_order',
          path + `.tick[${j}]`,
          'Shots are not in chronological order',
        );
    });
  });
  for (const ref of optionalPlayerReferences(files)) player(ref.key, ref.path, ref.index);
  return issues;
}
