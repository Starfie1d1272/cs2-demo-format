/**
 * Forward-compatibility & multi-version tests for parser/index.ts.
 *
 * Verifies:
 * 1. Parsing a 3.0 ZIP built from fixtures/v3-mid/.
 * 2. Parsing a 3.1 ZIP with 3.1 optional fields & weapons.json.
 * 3. Parsing a synthetic 3.99 ZIP with unknown top-level/nested fields and
 *    unregistered manifest.files keys (forward compatibility).
 * 4. All FLAG_* constants are exported and distinct powers of two.
 */

import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import JSZip from 'jszip';
import {
  createDemoModel,
  frameTick,
  containsTick,
  invalidOptionalPlayerReference,
  selectRoundBombLifecycle,
} from '../schemas/model/index.js';
import { consumerManifestSchema, parseDemoFile } from '../schemas/consumer.js';
import {
  parseDemoPackage,
  parseDemoModel,
  openDemoPackage,
  decodePosture,
  decodeReplayFlags,
  decodeReplayTrack,
  decodeDuelTrack,
  decodeShotTrack,
  decodeTrackFrames,
  FLAG_ALIVE,
  FLAG_HAS_BOMB,
  FLAG_HAS_DEFUSE_KIT,
  FLAG_HAS_HELMET,
  FLAG_IS_SCOPED,
  FLAG_IS_WALKING,
  FLAG_IS_AIRBORNE,
  FLAG_IS_DUCKING,
  FLAG_IS_IN_RELOAD,
} from '../parser/index.js';

async function buildZipFromFixture(dir: string): Promise<Buffer> {
  const zip = new JSZip();
  for (const name of readdirSync(dir)) {
    if (name.endsWith('.json')) {
      zip.file(name, readFileSync(join(dir, name), 'utf-8'));
    }
  }
  return zip.generateAsync({ type: 'nodebuffer' });
}

async function main() {
  // 0. Check FLAG_* constants
  const flags = [
    FLAG_ALIVE,
    FLAG_HAS_BOMB,
    FLAG_HAS_DEFUSE_KIT,
    FLAG_HAS_HELMET,
    FLAG_IS_SCOPED,
    FLAG_IS_WALKING,
    FLAG_IS_AIRBORNE,
    FLAG_IS_DUCKING,
    FLAG_IS_IN_RELOAD,
  ];
  assert.deepEqual(flags, [1, 2, 4, 8, 16, 32, 64, 128, 256]);

  // 1. 3.0 fixture ZIP
  const fixtureDir = join(process.cwd(), 'fixtures', 'v3-mid');
  const buf30 = await buildZipFromFixture(fixtureDir);
  const pkg30 = await parseDemoPackage(buf30);
  assert.equal(pkg30.manifest.schemaVersion, 'cs2-demo-format/3.0');
  assert.equal(pkg30.files.players.length, 10);
  assert.equal(pkg30.files.rounds.length, 21);
  assert.ok(pkg30.files.replay);
  const firstRound = pkg30.files.replay.rounds[0];
  const decoded = decodeTrackFrames(firstRound.players[0], firstRound, pkg30.files.replay.meta);
  assert.equal(decoded.length, firstRound.frameCount);

  const model = await parseDemoModel(buf30);
  const planted = pkg30.files.bombs.find((b) => b.type === 'planted')!;
  const terminal = { ...planted, type: 'defused' as const };
  assert.equal(selectRoundBombLifecycle([terminal, planted])?.defuseTick, null);
  assert.equal(
    selectRoundBombLifecycle([planted, { ...terminal, roundNumber: planted.roundNumber + 1 }])
      ?.defuseTick,
    null,
  );
  assert.equal(selectRoundBombLifecycle([planted, terminal])?.defuseTick, planted.tick);
  assert.equal(model.player(-1), undefined);

  assert.deepEqual(model.files, pkg30.files);
  assert.deepEqual(model.issues(), []);
  const window = model.eventWindow(firstRound.roundNumber)!;
  assert.equal(window.nextStartTick, pkg30.files.rounds[1].startTick);
  assert.ok(containsTick(window, window.resultTick));
  assert.ok(!containsTick(window, window.endExclusive));
  assert.equal(frameTick(firstRound, firstRound.frameCount), undefined);
  assert.equal(
    model.playerRound(firstRound.roundNumber, firstRound.players[0].playerIndex)?.player,
    model.player(firstRound.players[0].playerIndex),
  );
  assert.deepEqual(
    model.replayTrack(firstRound.roundNumber, firstRound.players[0].playerIndex),
    decodeReplayTrack(firstRound.players[0], model.files.replay!, model.files.players!),
  );
  assert.equal(model.replayObservation(FLAG_ALIVE | FLAG_IS_SCOPED).isScoped, null);
  assert.equal(model.replayObservation(FLAG_HAS_BOMB).hasBomb, null);
  const eventRows = model.roundEvents(1, 'kills');
  assert.deepEqual(
    eventRows,
    pkg30.files.kills.filter((k) => k.roundNumber === 1),
  );
  const badRefs = {
    ...pkg30.files,
    replay: {
      ...model.files.replay!,
      rounds: [{ ...firstRound, players: [{ ...firstRound.players[0], playerIndex: 999 }] }],
    },
  };
  assert.equal(invalidOptionalPlayerReference(badRefs, pkg30.files.players.length), 'replay');
  assert.ok(
    createDemoModel(model.manifest, badRefs)
      .issues()
      .some((issue) => issue.key === 'replay' && issue.code === 'unknown_player'),
  );
  const selectedModel = await (await openDemoPackage(buf30)).readModel(['rounds']);
  assert.equal(selectedModel.stream('rounds').state, 'loaded');
  assert.equal(selectedModel.stream('replay').state, 'unloaded');
  assert.equal(selectedModel.stream('weapons').state, 'missing');
  assert.equal(selectedModel.playerRound(1, 0), undefined);
  const selected = await openDemoPackage(buf30);
  assert.equal(selected.status('replay'), 'unloaded');
  assert.equal(selected.status('weapons'), 'missing');
  assert.equal(await selected.read('weapons'), undefined);
  const [a, b] = await Promise.all([selected.read('kills'), selected.read('kills')]);
  assert.equal(a, b);
  assert.deepEqual(a, pkg30.files.kills);
  assert.equal(selected.status('kills'), 'loaded');
  assert.equal(selected.status('replay'), 'unloaded');
  assert.deepEqual(await selected.readAll(), pkg30);
  const rawDuel = pkg30.files.duels!.windows[0];
  const badDuel = { ...rawDuel, frameCount: rawDuel.frameCount + 1 };
  assert.throws(
    () => parseDemoFile('duels', { ...pkg30.files.duels, windows: [badDuel] }),
    /expected/,
  );

  // The JSON validator must retain the high-volume columns and reject bad ones.
  const replay = pkg30.files.replay;
  const player = firstRound.players[0];
  const checked = parseDemoFile('replay', replay).rounds[0].players[0];
  assert.equal(checked.x, player.x);
  assert.equal(checked.grenades, player.grenades);
  const duels = pkg30.files.duels!;
  assert.equal(
    parseDemoFile('duels', duels).windows[0].players[0].hp,
    duels.windows[0].players[0].hp,
  );
  const withPlayer = (patch: Partial<typeof player>) => ({
    ...replay,
    rounds: [{ ...firstRound, players: [{ ...player, ...patch }] }],
  });
  assert.throws(() => parseDemoFile('replay', withPlayer({ x: player.x.slice(1) })), /expected/);
  assert.throws(() => parseDemoFile('replay', withPlayer({ hp: [0.5, ...player.hp.slice(1)] })));
  assert.throws(
    () =>
      parseDemoFile(
        'replay',
        withPlayer({ weapon: [replay.weaponDict.length, ...player.weapon.slice(1)] }),
      ),
    /dictionary/,
  );
  assert.throws(() => parseDemoFile('kills', undefined));

  // A non-unit scale catches multiplication vs division. Plain columns never accumulate.
  const probe = {
    ...player,
    x: [2, -5],
    y: [1, 0],
    z: [0, 1],
    yaw: [-17, 2],
    pitch: [50, -20],
    money: [800, -500],
    equipValue: [0, 500],
    weapon: [-1, 0],
    place: [0, -1],
    flags: [1, 511],
    hp: [100, 75],
    flash: [0, 15],
  };
  const stream = { ...replay, meta: { ...replay.meta, coordScale: 3, angleScale: 10 } };
  const view = decodeReplayTrack(probe, stream, pkg30.files.players);
  assert.equal(view.player, pkg30.files.players[player.playerIndex]);
  assert.deepEqual(view.x, [6, -9]);
  assert.deepEqual(view.yaw, [-1.7, -1.5]);
  assert.deepEqual(view.money, [800, 300]);
  assert.deepEqual(view.equipValue, [0, 500]);
  assert.deepEqual(view.weapon, [null, replay.weaponDict[0]]);
  assert.deepEqual(view.place, [replay.placeDict[0], null]);
  assert.deepEqual(view.hp, [100, 75]);
  assert.equal(decodePosture(undefined), null);
  assert.ok(Object.values(decodeReplayFlags(511)).every(Boolean));
  assert.equal(decodeReplayFlags(1).isScoped, false);
  assert.throws(() => decodeReplayTrack(probe, stream, []), RangeError);
  assert.equal(
    decodeTrackFrames(probe, { startTick: 1, tickStep: 8, frameCount: 2 }, stream.meta)[1].flash,
    1.5,
  );
  const duel = duels.windows[0].players[0];
  assert.equal(
    decodeDuelTrack(duel, duels, pkg30.files.players).player,
    pkg30.files.players[duel.playerIndex],
  );
  const shots = pkg30.files.shots!;
  const shot = decodeShotTrack(
    { ...shots.tracks[0], tick: [15, 2], accuracyPenalty: [5, 55] },
    shots,
    pkg30.files.players,
  );
  assert.deepEqual(shot.tick, [15, 17]);
  assert.deepEqual(shot.accuracyPenalty, [0.005, 0.055]);

  // 2. 3.1 synthetic ZIP (upgraded from v3-mid with 3.1 fields + weapons.json)
  const zip31 = await JSZip.loadAsync(buf30);
  const manifest31 = JSON.parse(await zip31.file('manifest.json')!.async('text'));
  manifest31.schemaVersion = 'cs2-demo-format/3.1';
  manifest31.files.weapons = 'weapons.json';
  zip31.file('manifest.json', JSON.stringify(manifest31));

  const players31 = JSON.parse(await zip31.file('players.json')!.async('text'));
  players31[0].crosshairCode = 'CSGO-s5Qbj-nvF89-cJjDd-mRdSG-5Yt4N';
  zip31.file('players.json', JSON.stringify(players31));

  const kills31 = JSON.parse(await zip31.file('kills.json')!.async('text'));
  kills31[0].killerBlinded = true;
  zip31.file('kills.json', JSON.stringify(kills31));

  const grenades31 = JSON.parse(await zip31.file('grenades.json')!.async('text'));
  grenades31[0].firePoints = [{ x: 100, y: 200, z: 10 }];
  zip31.file('grenades.json', JSON.stringify(grenades31));

  zip31.file(
    'weapons.json',
    JSON.stringify([
      {
        roundNumber: 1,
        entityId: 42,
        weapon: 'ak47',
        startTick: firstRound.startTick + 10,
        endTick: firstRound.startTick + 120,
        previousOwnerIndex: 0,
        startPosition: { x: 10, y: 20, z: 30 },
        endPosition: { x: 12, y: 22, z: 30 },
      },
    ]),
  );

  const buf31 = await zip31.generateAsync({ type: 'nodebuffer' });
  const pkg31 = await parseDemoPackage(buf31);
  assert.equal(pkg31.manifest.schemaVersion, 'cs2-demo-format/3.1');
  assert.equal(pkg31.files.players[0].crosshairCode, 'CSGO-s5Qbj-nvF89-cJjDd-mRdSG-5Yt4N');
  assert.equal(pkg31.files.kills[0].killerBlinded, true);
  assert.equal(pkg31.files.grenades[0].firePoints?.length, 1);
  assert.equal(pkg31.files.weapons?.length, 1);

  // 3. 3.99 forward-compatibility ZIP (unknown fields, nested unknown fields, unknown file key)
  const zip32 = await JSZip.loadAsync(buf31);
  const manifest32 = JSON.parse(await zip32.file('manifest.json')!.async('text'));
  manifest32.demo.gameBuild = null;
  manifest32.demo.headerBuildNumber = 10680;
  manifest32.demo.patchVersion = 14138;
  manifest32.schemaVersion = 'cs2-demo-format/3.2';
  assert.equal(consumerManifestSchema.parse(manifest32).demo.patchVersion, 14138);
  manifest32.schemaVersion = 'cs2-demo-format/3.99';
  manifest32.futureTopLevel = 'ignored';
  manifest32.exporter.futureNested = true;
  manifest32.files.futureAnalytics = 'future-analytics.json';
  zip32.file('manifest.json', JSON.stringify(manifest32));

  const match32 = JSON.parse(await zip32.file('match.json')!.async('text'));
  match32.futureField = 42;
  match32.teamA.futureNested = 'ignored';
  zip32.file('match.json', JSON.stringify(match32));

  const buf32 = await zip32.generateAsync({ type: 'nodebuffer' });
  const pkg32 = await parseDemoPackage(buf32);
  assert.equal(pkg32.manifest.schemaVersion, 'cs2-demo-format/3.99');
  assert.equal(pkg32.manifest.demo.headerBuildNumber, 10680);
  assert.equal(pkg32.manifest.demo.gameBuild, null);
  assert.equal(pkg32.manifest.demo.patchVersion, 14138);
  assert.equal(pkg32.files.match.mapName, 'de_anubis');

  // Corrupt bytes remain unread until requested. A real empty stream is loaded.
  const partial = await JSZip.loadAsync(buf32);
  partial.file('replay.json', 'NaN');
  partial.file('kills.json', '[]');
  partial.file('players.json', JSON.stringify([{ ...players31[0], name: 'NaN' }]));
  const bytes = () => partial.generateAsync({ type: 'nodebuffer' });
  const reader = await openDemoPackage(await bytes());
  assert.equal((await reader.read('players'))[0].name, 'NaN');
  assert.deepEqual(await reader.read('kills'), []);
  assert.equal(reader.status('kills'), 'loaded');
  assert.equal(reader.status('replay'), 'unloaded');
  await assert.rejects(reader.read('replay'), { key: 'replay', phase: 'parse' });
  assert.equal(reader.status('replay'), 'failed');
  const faultModel = await reader.readModel(['kills', 'replay']);
  assert.deepEqual(faultModel.stream('kills'), { state: 'loaded', value: [] });
  assert.equal(faultModel.stream('replay').state, 'failed');
  assert.equal(faultModel.postureObservation(FLAG_IS_SCOPED), null); // unknown 3.x
  assert.equal(
    createDemoModel(
      { ...model.manifest, schemaVersion: 'cs2-demo-format/3.2' },
      {},
    ).replayObservation(FLAG_ALIVE | FLAG_IS_SCOPED).isScoped,
    true,
  );

  await assert.rejects(reader.readAll(), { key: 'replay', phase: 'parse' });
  partial.remove('replay.json');
  const absent = await openDemoPackage(await bytes());
  assert.equal(absent.status('replay'), 'missing');
  await assert.rejects(absent.read('replay'), { key: 'replay', phase: 'missing' });
  partial.remove('kills.json');
  await assert.rejects(openDemoPackage(await bytes()), { key: 'kills', phase: 'missing' });
  delete manifest32.files.kills;
  partial.file('manifest.json', JSON.stringify(manifest32));
  await assert.rejects(openDemoPackage(await bytes()), { key: 'manifest', phase: 'validate' });
  for (const version of ['3.x', '3.1.1', '4.0']) {
    assert.throws(() =>
      consumerManifestSchema.parse({ ...manifest31, schemaVersion: 'cs2-demo-format/' + version }),
    );
  }

  // 4. Preserves array .min(1) constraint on duels.anchors even when loosened
  const zipBadDuels = await JSZip.loadAsync(buf31);
  const duelsBad = JSON.parse(await zipBadDuels.file('duels.json')!.async('text'));
  duelsBad.windows[0].anchors = [];
  zipBadDuels.file('duels.json', JSON.stringify(duelsBad));
  const bufBadDuels = await zipBadDuels.generateAsync({ type: 'nodebuffer' });
  await assert.rejects(() => parseDemoPackage(bufBadDuels));

  console.log('✅ parser/index.ts passed 3.0, 3.1, and 3.99 forward-compatibility tests');
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
