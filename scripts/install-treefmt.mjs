import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const probe = spawnSync("treefmt", ["--version"], { stdio: "inherit" });
if (probe.error?.code === "ENOENT") {
  const checkout = mkdtempSync(join(tmpdir(), "treefmt-"));
  try {
    execFileSync(
      "git",
      ["clone", "--depth", "1", "https://github.com/numtide/treefmt.git", checkout],
      {
        stdio: "inherit",
      },
    );
    execFileSync("go", ["install", "."], { cwd: checkout, stdio: "inherit" });
  } finally {
    rmSync(checkout, { recursive: true, force: true, maxRetries: 3 });
  }
} else if (probe.error) {
  throw probe.error;
} else {
  process.exitCode = probe.status ?? 1;
}
