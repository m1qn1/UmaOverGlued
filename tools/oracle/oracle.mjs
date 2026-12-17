// Parity oracle: runs UmaGluer's own TypeScript (umadump parser, filters, affinity) on an
// umadump export and writes every value the Rust port must reproduce.
//
// Usage:
//   node tools/oracle/oracle.mjs --umagluer <UmaGluer repo> --dump <trained_chara_data.json> \
//        --filters <filters.json> --targets <targets.json> --out <expected.json>
//
// --filters / --targets hold the raw values of localStorage `umagluer.filters` / `umagluer.targets`.
// The output contains no viewer_id; veterans are keyed by trained_chara_id.

import { register } from 'node:module'
import { readFile, writeFile } from 'node:fs/promises'
import { execFileSync } from 'node:child_process'
import { fileURLToPath, pathToFileURL } from 'node:url'
import path from 'node:path'
import { parseArgs } from 'node:util'

register('./hooks.mjs', import.meta.url)

const { values: args } = parseArgs({
  options: {
    umagluer: { type: 'string' },
    dump: { type: 'string' },
    filters: { type: 'string' },
    targets: { type: 'string' },
    out: { type: 'string' },
  },
})
for (const k of ['umagluer', 'dump', 'filters', 'targets', 'out']) {
  if (!args[k]) throw new Error(`missing --${k}`)
}

// UmaGluer's data loaders fetch the generated JSON by URL; serve it from disk.
globalThis.fetch = async (url) => {
  const text = await readFile(fileURLToPath(url), 'utf8')
  return { ok: true, status: 200, json: async () => JSON.parse(text) }
}
// loadFilters()/loadTargets() read localStorage; feed them the exported values so their
// normalisation code runs exactly as in the browser.
const storage = {
  'umagluer.filters': await readFile(args.filters, 'utf8'),
  'umagluer.targets': await readFile(args.targets, 'utf8'),
}
globalThis.localStorage = { getItem: (k) => storage[k] ?? null, setItem() {} }

const src = (p) => pathToFileURL(path.join(args.umagluer, 'src', p)).href
const { readUmadump } = await import(src('veterans/umadump.ts'))
const { loadCatalog, characterOf } = await import(src('veterans/catalog.ts'))
const { loadFilters, sparkStars, passesFilter, isHidden } = await import(src('veterans/filters.ts'))
const { g1Bonus, targetAffinity, targetAffinities } = await import(src('veterans/affinity.ts'))
const { loadTargets, sortByAcquired, whiteSparkKey } = await import(src('veterans/model.ts'))
const { loadMeta } = await import(src('data/index.ts'))

const catalog = await loadCatalog()
const charOf = (traineeId) => characterOf(catalog, traineeId)
const filters = loadFilters()
const targets = loadTargets()

/** Copy of the FilterContext in UmaGluer's src/veterans/view.ts (that module needs the DOM). */
const contextFor = (targetList) => ({
  affinity: (v, includeTargets) =>
    (includeTargets ? targetAffinities(catalog.affinity, charOf, v, targetList)[0]?.total : undefined) ??
    g1Bonus(v).total,
})
const ctx = contextFor(targets)

// Extra filters so every code path is covered even if the export lacks one.
const extraFilters = []
if (!filters.some((f) => f.conditions.some((c) => c.kind === 'affinity' && c.includeTargets))) {
  extraFilters.push({
    id: 'synthetic-J',
    name: 'Target affinity (synthetic)',
    active: true,
    conditions: [{ kind: 'affinity', value: 108, includeTargets: true }],
  })
}

// Parse the dump with the real importer, then order it the way the list does.
const rawDump = JSON.parse(await readFile(args.dump, 'utf8'))
const imported = await readUmadump(rawDump, catalog)
const veterans = sortByAcquired(
  imported.veterans.map((v, i) => ({ ...v, id: `v${i}`, createdAt: '1970-01-01T00:00:00.000Z' })),
)
const trainedCharaId = (v) => Number(v.importKey?.split(':')[2])

// Every spark key that occurs anywhere, in both scopes: matching these values makes every
// spark threshold agree, not just the ones in the exported filters.
const sparkKeys = new Map()
const addKey = (c) => sparkKeys.set(JSON.stringify(c), c)
for (const v of veterans) {
  for (const u of [v, ...v.parents]) {
    if (!u) continue
    for (const scope of ['total', 'veteran']) {
      addKey({ kind: 'blue', scope, spark: u.blue.type, stars: 0 })
      addKey({ kind: 'pink', scope, spark: u.pink.type, stars: 0 })
      for (const w of u.white) {
        if (w.kind === 'skill') addKey({ kind: 'skill', scope, skillId: w.skillId, stars: 0 })
        if (w.kind === 'race') addKey({ kind: 'race', scope, race: w.race, stars: 0 })
        if (w.kind === 'scenario') addKey({ kind: 'scenario', scope, scenarioId: w.scenarioId, stars: 0 })
      }
    }
  }
}
const sparkConditions = [...sparkKeys.values()].sort((a, b) => JSON.stringify(a).localeCompare(JSON.stringify(b)))

// Every character as a single target, to cover the whole affinity table.
const allCharacters = [...catalog.characterName.keys()].sort((a, b) => a - b)

const conditionValue = (v, c, context) =>
  c.kind === 'affinity' ? context.affinity(v, c.includeTargets) : sparkStars(v, c)

const umagluerCommit = (() => {
  try {
    return execFileSync('git', ['-C', args.umagluer, 'rev-parse', 'HEAD'], { encoding: 'utf8' }).trim()
  } catch {
    return null
  }
})()

const out = {
  meta: {
    generator: 'tools/oracle/oracle.mjs',
    umagluerCommit,
    gameDataSyncedAt: (await loadMeta()).syncedAt,
    dumpPath: args.dump,
    filtersPath: args.filters,
    targetsPath: args.targets,
    targets,
    filterContext: 'copy of src/veterans/view.ts filterContext',
  },
  skipped: imported.skipped,
  filters,
  extraFilters,
  sparkConditions,
  affinityCharacters: allCharacters,
  veterans: veterans.map((v, index) => ({
    index,
    trainedCharaId: trainedCharaId(v),
    traineeId: v.traineeId,
    acquiredAt: v.acquiredAt,
    parsed: {
      greenStars: v.greenStars,
      blue: v.blue,
      pink: v.pink,
      white: v.white.map(whiteSparkKey).sort(),
      whiteStars: Object.fromEntries(v.white.map((w) => [whiteSparkKey(w), w.stars])),
      g1Wins: [...v.g1Wins].sort(),
      parents: v.parents.map((p) =>
        p && {
          traineeId: p.traineeId,
          greenStars: p.greenStars,
          blue: p.blue,
          pink: p.pink,
          whiteStars: Object.fromEntries(p.white.map((w) => [whiteSparkKey(w), w.stars])),
          g1Wins: [...p.g1Wins].sort(),
        },
      ),
    },
    // Per exported filter: each condition's value and whether the filter passes.
    filters: [...filters, ...extraFilters].map((f) => ({
      id: f.id,
      values: f.conditions.map((c) => conditionValue(v, c, ctx)),
      passes: passesFilter(f, v, ctx),
    })),
    // The answer the overlay acts on: hidden = kept; not hidden = red box.
    hidden: isHidden(v, filters, ctx),
    hiddenWithExtra: isHidden(v, [...filters, ...extraFilters], ctx),
    sparkStars: sparkConditions.map((c) => sparkStars(v, c)),
    g1Bonus: g1Bonus(v).total,
    // Affinity score with targets on, for other target lists (exercises the G1 fallback).
    affinityNoTargets: contextFor([]).affinity(v, true),
    affinityOwnCharacterOnly: contextFor([charOf(v.traineeId)].filter((c) => c !== undefined)).affinity(v, true),
    // Per character as the only target: null when it is the veteran's own character.
    targetAffinity: allCharacters.map((t) => {
      const a = targetAffinity(catalog.affinity, charOf, v, t)
      return a && [a.direct, a.viaParents[0], a.viaParents[1], a.g1, a.total]
    }),
  })),
}

await writeFile(args.out, JSON.stringify(out, null, 1) + '\n')
const kept = out.veterans.filter((v) => v.hidden).length
console.log(
  `veterans ${out.veterans.length}, skipped ${out.skipped.length}, filters ${filters.length} (+${extraFilters.length} synthetic), ` +
    `kept ${kept}, boxed ${out.veterans.length - kept}, spark keys ${sparkConditions.length}, characters ${allCharacters.length}`,
)
