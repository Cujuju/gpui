import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { SHARED_SOURCE, dependents, select, steps, workspacePackages } from "../../verify.config.mjs";

const root = fileURLToPath(new URL("../..", import.meta.url));
const packages = workspacePackages(root);
const everyCrate = packages.map(({ name }) => name).sort();
const inRepo = (file) => existsSync(path.join(root, file));

function plan(changed, options = {}) {
  const selection = select({ packages, changed, exists: inRepo, ...options });
  return { ...selection, names: steps(selection, changed, () => true).map(({ name }) => name) };
}

test("a change tests its crate and the crates that use it", () => {
  const { reason, affected } = plan(["crates/gpui_renderer_wgpu/src/wgpu_renderer.rs"]);
  assert.equal(reason, null);
  assert.ok(affected.includes("gpui_renderer_wgpu"));
  assert.ok(!affected.includes("gpui_sum_tree"));

  const leaf = plan(["crates/sum_tree/src/sum_tree.rs"]).affected;
  for (const name of ["gpui_sum_tree", "gpui", "gpui_platform", "gpui_visual_tests", "gpui-macros"]) {
    assert.ok(leaf.includes(name), name);
  }
});

test("a nested crate owns its files", () => {
  const { affected } = plan(["crates/refineable/derive_refineable/src/derive_refineable.rs"]);
  assert.ok(affected.includes("gpui_derive_refineable"));
  assert.ok(affected.includes("gpui_refineable"));
});

test("dev-dependencies add the crate that tests with them, not its users", () => {
  const graph = [
    { name: "changed", dir: "a", uses: [], devUses: [] },
    { name: "user", dir: "b", uses: ["changed"], devUses: [] },
    { name: "tester", dir: "c", uses: [], devUses: ["user"] },
    { name: "tester-user", dir: "d", uses: ["tester"], devUses: [] },
  ];
  assert.deepEqual(dependents(graph, ["changed"]), ["changed", "tester", "user"]);
});

test("slow rendering tests run only for crates they render with", () => {
  assert.ok(plan(["crates/gpui/src/scene.rs"]).names.includes("visual tests"));
  assert.ok(!plan(["crates/gpui_platform_web/src/gpui_platform_web.rs"]).names.includes("visual tests"));
});

test("prose runs no Cargo tests", () => {
  const { affected, names } = plan(["docs/src/quick-start.md", "release_notes/fixed/removed.md", "README.md"]);
  assert.deepEqual(affected, []);
  assert.deepEqual(names, ["format", "selection tests", "release notes"]);
});

for (const [why, file] of Object.entries({
  lockfile: "Cargo.lock",
  "workspace manifest": "Cargo.toml",
  toolchain: "rust-toolchain.toml",
  "Cargo config": ".cargo/config.toml",
  "lint config": "clippy.toml",
  "crate manifest": "crates/sum_tree/Cargo.toml",
  "build script": "crates/gpui/build.rs",
  shader: "crates/gpui_renderer_d3d11/src/shaders.hlsl",
  fixture: "crates/gpui/test_fonts/GpuiTestColor.ttf",
  "shared font": "assets/fonts/lilex/Lilex-Regular.ttf",
  "shared test helper": "crates/gpui_platform/tests/desktop/mod.rs",
  "deleted source": "crates/sum_tree/src/deleted.rs",
  "selection itself": "verify.config.mjs",
  "unknown path": "new-directory/file.rs",
})) {
  test(`${why} runs everything, even beside a narrow change`, () => {
    const { reason, affected } = plan(["crates/sum_tree/src/sum_tree.rs", file]);
    assert.ok(reason?.includes(file));
    assert.deepEqual(affected, everyCrate);
  });
}

test("--full runs every step", () => {
  const { affected, names } = plan([], { full: true });
  assert.deepEqual(affected, everyCrate);
  assert.deepEqual(names, [
    "format", "selection tests", "release notes", "script tests", "clippy",
    "tests", "doctests", "visual tests", "example tests", "hot reload tests",
  ]);
});

test("Rust sources included across crates are declared shared", () => {
  const files = execFileSync("git", ["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", "crates/*.rs"], { cwd: root, encoding: "utf8" })
    .split("\0").filter((file) => file && inRepo(file));
  const owner = (file) => file.split("/").slice(0, 2).join("/");
  let found = 0;
  for (const file of files) {
    for (const [, target] of readFileSync(path.join(root, file), "utf8").matchAll(/"((?:\.\.\/)+[^"\n]+\.rs)"/g)) {
      const included = path.posix.join(path.posix.dirname(file), target);
      if (owner(included) === owner(file)) continue;
      found++;
      assert.match(included, SHARED_SOURCE, `${file} includes ${included}`);
    }
  }
  assert.ok(found > 0);
});
