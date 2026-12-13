import crypto from "node:crypto";
import test from "node:test";
import assert from "node:assert/strict";
import {
  normalizeUsername,
  buildPairKey,
  isPresenceOnline,
  validateRequestPair,
  encodeBson,
  decodeBson,
  encodeOpMsg,
  decodeOpMsg,
  parseMongoUri,
  scramDeriveSaltedPassword,
  md5Hex,
} from "../src/index.js";

test("normalizeUsername accepts valid 3..16 Minecraft handles and rejects invalid ones", () => {
  assert.deepEqual(normalizeUsername("  MrKimReal "), {
    display: "MrKimReal",
    lower: "mrkimreal",
  });
  assert.equal(normalizeUsername("ab"), null);
  assert.equal(normalizeUsername("has space"), null);
  assert.equal(normalizeUsername("way_too_long_handle_17"), null);
  assert.equal(normalizeUsername("bad$char"), null);
});

test("buildPairKey produces deterministic canonical pair key regardless of order", () => {
  assert.equal(buildPairKey("Steve", "Alex"), "alex::steve");
  assert.equal(buildPairKey("alex", "STEVE"), "alex::steve");
});

test("validateRequestPair blocks self-friend requests and invalid handles", () => {
  const selfErr = validateRequestPair("MrKimReal", "mrkimreal");
  assert.equal(selfErr.ok, false);
  const valid = validateRequestPair("MrKimReal", "Alex_01");
  assert.equal(valid.ok, true);
  assert.equal(valid.pairKey, "alex_01::mrkimreal");
});

test("isPresenceOnline expires stale heartbeats older than 180 seconds", () => {
  const now = Date.now();
  assert.equal(isPresenceOnline({ online: true, updated_at: new Date(now - 30_000) }, now), true);
  assert.equal(isPresenceOnline({ online: true, updated_at: new Date(now - 240_000) }, now), false);
  assert.equal(isPresenceOnline({ online: false, updated_at: new Date(now - 5_000) }, now), false);
});

test("encodeBson and decodeBson round-trip nested docs, arrays, dates, binary, booleans, ints, and nulls", () => {
  const ts = new Date("2026-12-13T09:00:00.000Z");
  const sample = {
    ping: 1,
    ok: true,
    empty: null,
    name: "Conquest Tiếng Việt",
    list: ["alpha", 42, { nested: false }],
    ts,
    bin: new Uint8Array([1, 2, 3, 255]),
  };
  const bytes = encodeBson(sample);
  const decoded = decodeBson(bytes);
  assert.equal(decoded.ping, 1);
  assert.equal(decoded.ok, true);
  assert.equal(decoded.empty, null);
  assert.equal(decoded.name, "Conquest Tiếng Việt");
  assert.deepEqual(decoded.list, ["alpha", 42, { nested: false }]);
  assert.equal(decoded.ts.toISOString(), ts.toISOString());
  assert.deepEqual(Array.from(decoded.bin), [1, 2, 3, 255]);
});

test("encodeOpMsg and decodeOpMsg round-trip MongoDB OP_MSG envelope", () => {
  const frame = encodeOpMsg(7, { ping: 1, $db: "conquest_social" });
  const parsed = decodeOpMsg(frame);
  assert.equal(parsed.responseTo, 0);
  assert.equal(parsed.requestId, 7);
  assert.equal(parsed.opCode, 2013);
  assert.deepEqual(parsed.body, { ping: 1, $db: "conquest_social" });
});

test("parseMongoUri extracts credentials, hosts, database, and authSource", () => {
  const cfg = parseMongoUri(
    "mongodb://user_rw:p%40ss@h1.example.net:27017,h2.example.net:27017/conquest_social?ssl=true&authSource=admin"
  );
  assert.equal(cfg.username, "user_rw");
  assert.equal(cfg.password, "p@ss");
  assert.equal(cfg.database, "conquest_social");
  assert.equal(cfg.authSource, "admin");
  assert.deepEqual(cfg.hosts, [
    { hostname: "h1.example.net", port: 27017 },
    { hostname: "h2.example.net", port: 27017 },
  ]);
});

test("scramDeriveSaltedPassword matches Node crypto.pbkdf2Sync SHA-256 and SHA-1 output", async () => {
  const salt = Uint8Array.from(Buffer.from("W22ZaJ0SNY7soEsUEjb6gQ==", "base64"));
  const derived256 = await scramDeriveSaltedPassword("pencil", salt, 4096, "SHA-256");
  const expected256 = crypto.pbkdf2Sync("pencil", salt, 4096, 32, "sha256").toString("hex");
  assert.equal(Buffer.from(derived256).toString("hex"), expected256);

  const derived1 = await scramDeriveSaltedPassword("pencil", salt, 4096, "SHA-1");
  const expected1 = crypto.pbkdf2Sync("pencil", salt, 4096, 20, "sha1").toString("hex");
  assert.equal(Buffer.from(derived1).toString("hex"), expected1);
});

test("md5Hex matches Node crypto MD5 digest for MongoDB SCRAM-SHA-1 credential prep", () => {
  const sample = "conquest_social_rw:mongo:testpass";
  const expected = crypto.createHash("md5").update(sample).digest("hex");
  assert.equal(md5Hex(sample), expected);
});
