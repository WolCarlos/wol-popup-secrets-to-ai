import { validateManifest } from "../node_modules/@anthropic-ai/mcpb/dist/node/validate.js";

const [command, manifest] = process.argv.slice(2);
if (command !== "validate" || !manifest) {
  console.error("Usage: node scripts/mcpb.mjs validate <manifest.json>");
  process.exit(2);
}
process.exitCode = validateManifest(manifest) ? 0 : 1;
