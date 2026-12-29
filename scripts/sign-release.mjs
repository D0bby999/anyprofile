#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Zero-Go replacement for tools/release: signs latest.json and engines.json
// with the exact same Ed25519 seed (UPDATE_SIGNING_KEY) and wire format as
// legacy Go internal/update so both Go v2.0.x and Rust v2.1+ updaters verify it.

import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";

// ASN.1 DER PKCS#8 header for a 32-byte raw Ed25519 private seed (RFC 8410).
const ED25519_PKCS8_PREFIX = Buffer.from(
  "302e020100300506032b657004220420",
  "hex",
);

function loadPrivateKey() {
  const b64 = (process.env.UPDATE_SIGNING_KEY || "").trim();
  if (!b64) {
    throw new Error("UPDATE_SIGNING_KEY env var is required (base64 32-byte Ed25519 seed)");
  }
  const seed = Buffer.from(b64, "base64");
  if (seed.length !== 32) {
    throw new Error(`UPDATE_SIGNING_KEY decoded to ${seed.length} bytes, want 32`);
  }
  return crypto.createPrivateKey({
    key: Buffer.concat([ED25519_PKCS8_PREFIX, seed]),
    format: "der",
    type: "pkcs8",
  });
}

function sha256File(filePath) {
  const h = crypto.createHash("sha256");
  h.update(fs.readFileSync(filePath));
  return h.digest("hex");
}

function signEd25519(privKey, msgBuf) {
  return crypto.sign(null, msgBuf, privKey).toString("base64");
}

function signEnginesFile(privKey, enginesPath) {
  const raw = fs.readFileSync(enginesPath, "utf8");
  const parsed = JSON.parse(raw);
  if (!Array.isArray(parsed)) {
    throw new Error(`${enginesPath} must contain a JSON array`);
  }
  const compact = JSON.stringify(parsed);
  const msg = Buffer.from(`anyprofile-engines\n${compact}`, "utf8");
  return {
    engines: parsed,
    enginesSig: signEd25519(privKey, msg),
  };
}

function parseFlags(argv) {
  const flags = {};
  const pos = [];
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a.startsWith("-") && i + 1 < argv.length) {
      flags[a.replace(/^-+/, "")] = argv[++i];
    } else {
      pos.push(a);
    }
  }
  return { flags, pos };
}

function cmdPubkey() {
  const priv = loadPrivateKey();
  const pubDer = crypto.createPublicKey(priv).export({ format: "der", type: "spki" });
  // Last 32 bytes of Ed25519 SPKI DER are the raw public key.
  console.log(pubDer.subarray(pubDer.length - 32).toString("base64"));
}

function cmdManifest(argv) {
  const { flags, pos } = parseFlags(argv);
  const version = (flags.version || "").trim();
  const baseUrl = (flags["base-url"] || "").trim().replace(/\/+$/, "");
  const notesFile = flags["notes-file"] || "";
  const enginesFile = flags.engines || "";
  const out = flags.o || "";

  if (!/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(version)) {
    throw new Error(`invalid -version: ${version}`);
  }
  if (!baseUrl.startsWith("https://")) {
    throw new Error(`-base-url must be https:// (got ${baseUrl})`);
  }
  if (pos.length === 0) {
    throw new Error("manifest needs at least one platform=file pair");
  }

  const priv = loadPrivateKey();
  const manifest = {
    version,
    date: new Date().toISOString().slice(0, 10),
    notes: notesFile ? fs.readFileSync(notesFile, "utf8").trim() : "",
    assets: {},
  };

  if (enginesFile) {
    const { engines, enginesSig } = signEnginesFile(priv, enginesFile);
    manifest.engines = engines;
    manifest.enginesSig = enginesSig;
  }

  for (const pair of pos) {
    const eq = pair.indexOf("=");
    if (eq <= 0) {
      throw new Error(`${pair} is not platform=file`);
    }
    const plat = pair.slice(0, eq);
    const file = pair.slice(eq + 1);
    const sum = sha256File(file);
    const msg = Buffer.from(`anyprofile-update\n${version}\n${plat}\n${sum}`, "utf8");
    manifest.assets[plat] = {
      url: `${baseUrl}/${path.basename(file)}`,
      sha256: sum,
      sig: signEd25519(priv, msg),
    };
  }

  const json = JSON.stringify(manifest, null, 2) + "\n";
  if (out) {
    fs.writeFileSync(out, json, "utf8");
  } else {
    process.stdout.write(json);
  }
}

function cmdEngines(argv) {
  const { flags, pos } = parseFlags(argv);
  const manifestPath = flags.manifest || "";
  if (!manifestPath || pos.length !== 1) {
    throw new Error("engines needs -manifest latest.json <engines.json>");
  }
  const m = JSON.parse(fs.readFileSync(manifestPath, "utf8"));
  const priv = loadPrivateKey();
  const { engines, enginesSig } = signEnginesFile(priv, pos[0]);
  m.engines = engines;
  m.enginesSig = enginesSig;
  fs.writeFileSync(manifestPath, JSON.stringify(m, null, 2) + "\n", "utf8");
}

try {
  const [sub, ...rest] = process.argv.slice(2);
  if (sub === "manifest") cmdManifest(rest);
  else if (sub === "engines") cmdEngines(rest);
  else if (sub === "pubkey") cmdPubkey();
  else {
    throw new Error("usage: sign-release.mjs <pubkey|manifest|engines> ...");
  }
} catch (err) {
  console.error("sign-release:", err.message || err);
  process.exit(1);
}
