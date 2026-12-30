// Local verification plan: the crates a change can affect, or every check when that cannot be known.
import { execFileSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import path from 'node:path';

// No Cargo target reads these. The docs and website builds have their own workflows.
const NOT_BUILT = /^(?:docs|release_notes|website|\.agents|\.claude|\.github\/workflows)\/|^[^/]+\.md$|^\.gitignore$|^\.config\/typos\.toml$/;
// Other crates include these with `#[path]`, which Cargo's dependency graph does not show.
export const SHARED_SOURCE = /^crates\/gpui_platform\/tests\/(?:native|desktop)\//;
// The visual tests draw through TestAppContext with only the text system and headless renderer of
// a backend, so they never run these files. Clippy still compiles them. Files not listed run them.
const NOT_DRAWN = new RegExp([
  '^crates/(?!gpui_visual_tests/)[^/]+/(?:benches|examples|tests)/',
  '^crates/gpui/src/(?:bench|app/(?:bench_context|test_app_context_tests|visual_test_context)|platform/visual_test)\\.rs$',
  '^crates/gpui_platform_windows/src/(?:clipboard|destination_list|dialog|dispatcher|display|keyboard|messages|platform|platform/.+|system_notifications|system_settings|vsync|vsync_worker|window|window/.+)\\.rs$',
].join('|'));
const VISUAL_TESTS = 'gpui_visual_tests';
// Too large for the repository, so each checkout downloads it once.
const CJK_FONT = 'crates/gpui_visual_tests/fonts/noto/NotoSansCJKsc-Regular.otf';
const LEAK_DETECTION = ['--config', 'env.GPUI_LEAK_DETECTION="1"'];

/** @typedef {{ name: string, dir: string, uses: string[], devUses: string[] }} Package */

/** Workspace packages with the workspace crates each one uses on this host.
 * @param {string} root @returns {Package[]} */
export function workspacePackages(root) {
  const run = (/** @type {string} */ command, /** @type {string[]} */ args) =>
    execFileSync(command, args, { cwd: root, encoding: 'utf8', maxBuffer: 256 * 1024 * 1024, stdio: ['ignore', 'pipe', 'pipe'] });
  const host = /^host: (.+)$/m.exec(run('rustc', ['-vV']))[1].trim();
  const metadata = JSON.parse(run('cargo', ['metadata', '--locked', '--all-features', '--format-version', '1', '--filter-platform', host]));
  const members = new Set(metadata.workspace_members);
  const byId = new Map(metadata.packages.map((item) => [item.id, item]));
  return metadata.resolve.nodes.filter(({ id }) => members.has(id)).map(({ id, deps }) => {
    const uses = (/** @type {boolean} */ dev) => deps
      .filter((dep) => members.has(dep.pkg) && dep.dep_kinds.some(({ kind }) => (kind === 'dev') === dev))
      .map((dep) => byId.get(dep.pkg).name);
    const { name, manifest_path: manifest } = byId.get(id);
    return { name, dir: path.relative(metadata.workspace_root, path.dirname(manifest)).replaceAll('\\', '/'), uses: uses(false), devUses: uses(true) };
  });
}

/** Dev-dependencies affect a crate's own tests but not the crates that use it.
 * @param {Package[]} packages @param {Iterable<string>} changed @returns {string[]} */
export function dependents(packages, changed) {
  const affected = new Set(changed);
  for (let size = -1; size !== affected.size;) {
    size = affected.size;
    for (const { name, uses } of packages) if (uses.some((used) => affected.has(used))) affected.add(name);
  }
  const testsOnly = packages.filter(({ devUses }) => devUses.some((used) => affected.has(used)));
  return [...new Set([...affected, ...testsOnly.map(({ name }) => name)])].sort();
}

/** @typedef {{ reason: string | null, affected: string[], drawn: boolean }} Selection */

/** @param {{ packages: Package[], changed: string[], full?: boolean, exists: (file: string) => boolean }} input
 * @returns {Selection} */
export function select({ packages, changed, full = false, exists }) {
  const everything = (/** @type {string} */ reason) => ({ reason, affected: packages.map(({ name }) => name).sort(), drawn: true });
  if (full) return everything('--full');
  const direct = new Set();
  const drawn = new Set();
  const innermost = [...packages].sort((a, b) => b.dir.length - a.dir.length);
  for (const file of changed) {
    if (NOT_BUILT.test(file)) continue;
    if (!exists(file)) return everything(`removed ${file}`);
    if (SHARED_SOURCE.test(file)) return everything(`shared ${file}`);
    const owner = innermost.find(({ dir }) => file.startsWith(`${dir}/`));
    // Fixtures, shaders and manifests are read by paths that the dependency graph does not show.
    if (!owner || !file.endsWith('.rs') || file === `${owner.dir}/build.rs`) return everything(`untraceable ${file}`);
    direct.add(owner.name);
    if (!NOT_DRAWN.test(file)) drawn.add(owner.name);
  }
  return { reason: null, affected: dependents(packages, direct), drawn: dependents(packages, drawn).includes(VISUAL_TESTS) };
}

/** @param {Selection} selection @param {string[]} changed @param {(file: string) => boolean} exists */
export function steps({ reason, affected, drawn }, changed, exists) {
  const cargo = (/** @type {string} */ name, /** @type {string[]} */ ...args) =>
    ({ name, command: ['cargo', ...args], resources: 'exclusive' });
  const only = (/** @type {string[]} */ names) => names.flatMap((name) => ['-p', name]);
  const tested = affected.filter((name) => name !== VISUAL_TESTS);
  const touches = (/** @type {RegExp} */ pattern) => reason !== null || changed.some((file) => pattern.test(file));

  const result = [
    { name: 'format', command: ['cargo', 'fmt', '--all', '--', '--check'], resources: 'light' },
    { name: 'selection tests', command: [process.execPath, '--test', 'script/lib/verify.test.mjs'], resources: 'light' },
    { name: 'release notes', command: [process.execPath, 'script/release-notes', 'check'], resources: 'light' },
  ];
  if (touches(/^script\//)) {
    result.push({ name: 'script tests', command: [process.execPath, '--test', 'script/lib/release-notes.test.mjs', 'crates/gpui_visual_tests/tests/suite.test.mjs'], resources: 'light' });
  }
  if (affected.length) {
    result.push(cargo('clippy', 'clippy', '--locked', ...only(affected), '--release', '--all-targets', '--all-features', '--', '--deny', 'warnings'));
    // Dev-dependencies and --all-features turn on test-support in every other build.
    result.push(cargo('check without test-support', 'check', '--locked', ...only(affected)));
  }
  if (tested.length) {
    // Clippy compiles the examples and benchmarks, so the test build leaves them out.
    result.push(cargo('tests', ...LEAK_DETECTION, 'test', '--locked', ...only(tested), '--lib', '--bins', '--tests', '--no-fail-fast'));
    result.push(cargo('doctests', ...LEAK_DETECTION, 'test', '--locked', ...only(tested), '--doc', '--no-fail-fast'));
  }
  if (drawn) {
    if (!exists(CJK_FONT)) {
      result.push({ name: 'visual test font', command: ['bash', 'crates/gpui_visual_tests/fonts/fetch-cjk-font.sh'], resources: 'light', prerequisite: true });
    }
    result.push({ ...cargo('visual tests', 'test', '--locked', '--release', '-p', VISUAL_TESTS, '--no-fail-fast'), needsBuild: true });
  }
  // On desktop hosts gpui_platform uses gpui and gpui tests with gpui_platform, so neither is affected alone.
  if (affected.includes('gpui')) {
    // Cargo silently skips these targets without the feature.
    result.push(cargo('test-support tests', ...LEAK_DETECTION, 'test', '--locked', '-p', 'gpui', '-p', 'gpui_platform',
      '--features', 'gpui/test-support,gpui_platform/test-support', '--examples', '--test', 'visual', '--no-fail-fast'));
    result.push(cargo('hot reload tests', ...LEAK_DETECTION, 'test', '--locked', '-p', 'gpui', '--lib', '--features', 'hot-reload', 'hot_reload::'));
    result.push(cargo('check without default features', 'check', '--locked', '-p', 'gpui_platform', '--no-default-features'));
  }
  return result;
}

/** @param {{ root: string, changed: string[], full: boolean }} context */
export default function checks({ root, changed, full }) {
  const packages = workspacePackages(root);
  const exists = (/** @type {string} */ file) => existsSync(path.join(root, file));
  const selection = select({ packages, changed, full, exists });
  const { reason, affected } = selection;
  const summary = reason ? `everything (${reason})` : affected.length ? `${affected.length} of ${packages.length} crates: ${affected.join(', ')}` : 'no crates affected';
  return { steps: steps(selection, changed, exists), summary };
}
