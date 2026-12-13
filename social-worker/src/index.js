const USERNAME_RE = /^[A-Za-z0-9_]{3,16}$/;
const OBJECT_ID_RE = /^[0-9a-fA-F]{24}$/;
const PRESENCE_TTL_MS = 180_000;
const OP_MSG = 2013;

const enc = new TextEncoder();
const dec = new TextDecoder();

const CORS_HEADERS = {
  "access-control-allow-origin": "*",
  "access-control-allow-methods": "GET, POST, OPTIONS",
  "access-control-allow-headers": "content-type",
  "cache-control": "no-store",
};

export function normalizeUsername(raw) {
  const display = String(raw || "").trim();
  if (!USERNAME_RE.test(display)) return null;
  return { display, lower: display.toLowerCase() };
}

export function buildPairKey(a, b) {
  const la = String(a || "").trim().toLowerCase();
  const lb = String(b || "").trim().toLowerCase();
  return la <= lb ? `${la}::${lb}` : `${lb}::${la}`;
}

export function validateRequestPair(fromRaw, toRaw) {
  const from = normalizeUsername(fromRaw);
  const to = normalizeUsername(toRaw);
  if (!from || !to) {
    return { ok: false, error: "Username must be 3 to 16 letters, digits, or underscores." };
  }
  if (from.lower === to.lower) {
    return { ok: false, error: "Cannot add yourself as a friend." };
  }
  return { ok: true, from, to, pairKey: buildPairKey(from.lower, to.lower) };
}

export function isPresenceOnline(doc, nowMs = Date.now()) {
  if (!doc || !doc.online || !doc.updated_at) return false;
  const ts = doc.updated_at instanceof Date ? doc.updated_at.getTime() : Date.parse(doc.updated_at);
  if (!Number.isFinite(ts)) return false;
  return nowMs - ts <= PRESENCE_TTL_MS;
}

export function parseMongoUri(uri) {
  const s = String(uri || "").trim();
  if (!s.startsWith("mongodb://")) {
    throw new Error("MONGODB_URI must use standard mongodb:// seed host format.");
  }
  const rest = s.slice("mongodb://".length);
  const atIdx = rest.lastIndexOf("@");
  if (atIdx < 0) throw new Error("MONGODB_URI missing credentials.");
  const creds = rest.slice(0, atIdx);
  const colonIdx = creds.indexOf(":");
  if (colonIdx < 0) throw new Error("MONGODB_URI missing password.");
  const username = decodeURIComponent(creds.slice(0, colonIdx));
  const password = decodeURIComponent(creds.slice(colonIdx + 1));

  const hostAndPath = rest.slice(atIdx + 1);
  const slashIdx = hostAndPath.indexOf("/");
  const hostsRaw = slashIdx >= 0 ? hostAndPath.slice(0, slashIdx) : hostAndPath;
  const pathAndQuery = slashIdx >= 0 ? hostAndPath.slice(slashIdx + 1) : "";
  const qIdx = pathAndQuery.indexOf("?");
  const database = (qIdx >= 0 ? pathAndQuery.slice(0, qIdx) : pathAndQuery) || "conquest_social";
  const query = new URLSearchParams(qIdx >= 0 ? pathAndQuery.slice(qIdx + 1) : "");

  const hosts = hostsRaw
    .split(",")
    .map((h) => h.trim())
    .filter(Boolean)
    .map((h) => {
      const idx = h.lastIndexOf(":");
      return idx > 0
        ? { hostname: h.slice(0, idx), port: Number.parseInt(h.slice(idx + 1), 10) || 27017 }
        : { hostname: h, port: 27017 };
    });

  return {
    username,
    password,
    hosts,
    database,
    authSource: query.get("authSource") || "admin",
  };
}

function concatBytes(chunks) {
  let total = 0;
  for (const c of chunks) total += c.length;
  const out = new Uint8Array(total);
  let off = 0;
  for (const c of chunks) {
    out.set(c, off);
    off += c.length;
  }
  return out;
}

function hexToBytes(hex) {
  const out = new Uint8Array(hex.length / 2);
  for (let i = 0; i < out.length; i++) {
    out[i] = Number.parseInt(hex.slice(i * 2, i * 2 + 2), 16);
  }
  return out;
}

function bytesToHex(bytes) {
  let out = "";
  for (let i = 0; i < bytes.length; i++) {
    out += bytes[i].toString(16).padStart(2, "0");
  }
  return out;
}

function bytesToBase64(bytes) {
  let bin = "";
  for (let i = 0; i < bytes.length; i++) bin += String.fromCharCode(bytes[i]);
  return btoa(bin);
}

function base64ToBytes(b64) {
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

function writeInt32(n) {
  const buf = new Uint8Array(4);
  new DataView(buf.buffer).setInt32(0, n, true);
  return buf;
}

function writeInt64(n) {
  const buf = new Uint8Array(8);
  new DataView(buf.buffer).setBigInt64(0, BigInt(Math.trunc(n)), true);
  return buf;
}

function writeFloat64(n) {
  const buf = new Uint8Array(8);
  new DataView(buf.buffer).setFloat64(0, n, true);
  return buf;
}

function encodeBsonElement(key, val) {
  if (val === undefined) return null;
  const keyBytes = enc.encode(key);
  const keyPart = new Uint8Array(keyBytes.length + 1);
  keyPart.set(keyBytes, 0);

  if (val === null) {
    return concatBytes([new Uint8Array([0x0a]), keyPart]);
  }
  if (typeof val === "boolean") {
    return concatBytes([new Uint8Array([0x08]), keyPart, new Uint8Array([val ? 1 : 0])]);
  }
  if (typeof val === "number") {
    if (Number.isInteger(val) && val >= -2147483648 && val <= 2147483647) {
      return concatBytes([new Uint8Array([0x10]), keyPart, writeInt32(val)]);
    }
    return concatBytes([new Uint8Array([0x01]), keyPart, writeFloat64(val)]);
  }
  if (typeof val === "string") {
    const s = enc.encode(val);
    return concatBytes([
      new Uint8Array([0x02]),
      keyPart,
      writeInt32(s.length + 1),
      s,
      new Uint8Array([0]),
    ]);
  }
  if (val instanceof Date) {
    return concatBytes([new Uint8Array([0x09]), keyPart, writeInt64(val.getTime())]);
  }
  if (val instanceof Uint8Array) {
    return concatBytes([
      new Uint8Array([0x05]),
      keyPart,
      writeInt32(val.length),
      new Uint8Array([0x00]),
      val,
    ]);
  }
  if (Array.isArray(val)) {
    const docObj = {};
    for (let i = 0; i < val.length; i++) docObj[String(i)] = val[i];
    return concatBytes([new Uint8Array([0x04]), keyPart, encodeBson(docObj)]);
  }
  if (typeof val === "object" && typeof val.$oid === "string" && OBJECT_ID_RE.test(val.$oid)) {
    return concatBytes([new Uint8Array([0x07]), keyPart, hexToBytes(val.$oid)]);
  }
  if (typeof val === "object") {
    return concatBytes([new Uint8Array([0x03]), keyPart, encodeBson(val)]);
  }
  return null;
}

export function encodeBson(obj) {
  const parts = [];
  for (const [k, v] of Object.entries(obj)) {
    const el = encodeBsonElement(k, v);
    if (el) parts.push(el);
  }
  const body = concatBytes(parts);
  const totalLen = 4 + body.length + 1;
  return concatBytes([writeInt32(totalLen), body, new Uint8Array([0])]);
}

function decodeBsonAt(bytes, offset, asArray = false) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const docLen = view.getInt32(offset, true);
  const end = offset + docLen - 1;
  let pos = offset + 4;
  const out = asArray ? [] : {};

  while (pos < end) {
    const type = bytes[pos++];
    if (type === 0) break;
    let keyEnd = pos;
    while (keyEnd < end && bytes[keyEnd] !== 0) keyEnd++;
    const key = dec.decode(bytes.subarray(pos, keyEnd));
    pos = keyEnd + 1;

    let value;
    switch (type) {
      case 0x01:
        value = view.getFloat64(pos, true);
        pos += 8;
        break;
      case 0x02: {
        const len = view.getInt32(pos, true);
        pos += 4;
        value = dec.decode(bytes.subarray(pos, pos + len - 1));
        pos += len;
        break;
      }
      case 0x03: {
        const sub = decodeBsonAt(bytes, pos, false);
        value = sub.value;
        pos = sub.nextOffset;
        break;
      }
      case 0x04: {
        const sub = decodeBsonAt(bytes, pos, true);
        value = sub.value;
        pos = sub.nextOffset;
        break;
      }
      case 0x05: {
        const len = view.getInt32(pos, true);
        pos += 5; // len + subtype
        value = bytes.slice(pos, pos + len);
        pos += len;
        break;
      }
      case 0x07:
        value = bytesToHex(bytes.subarray(pos, pos + 12));
        pos += 12;
        break;
      case 0x08:
        value = bytes[pos++] !== 0;
        break;
      case 0x09:
        value = new Date(Number(view.getBigInt64(pos, true)));
        pos += 8;
        break;
      case 0x0a:
        value = null;
        break;
      case 0x10:
        value = view.getInt32(pos, true);
        pos += 4;
        break;
      case 0x11: // Timestamp
      case 0x12:
        value = Number(view.getBigInt64(pos, true));
        pos += 8;
        break;
      case 0x13: // Decimal128 skip
        value = null;
        pos += 16;
        break;
      default:
        throw new Error(`Unsupported BSON type 0x${type.toString(16)}`);
    }

    if (asArray) out.push(value);
    else out[key] = value;
  }

  return { value: out, nextOffset: offset + docLen };
}

export function decodeBson(bytes) {
  return decodeBsonAt(bytes, 0, false).value;
}

export function encodeOpMsg(requestId, doc) {
  const body = encodeBson(doc);
  const totalLen = 16 + 4 + 1 + body.length;
  return concatBytes([
    writeInt32(totalLen),
    writeInt32(requestId),
    writeInt32(0),
    writeInt32(OP_MSG),
    writeInt32(0),
    new Uint8Array([0]),
    body,
  ]);
}

export function decodeOpMsg(frame) {
  const view = new DataView(frame.buffer, frame.byteOffset, frame.byteLength);
  const messageLength = view.getInt32(0, true);
  const requestId = view.getInt32(4, true);
  const responseTo = view.getInt32(8, true);
  const opCode = view.getInt32(12, true);
  if (opCode !== OP_MSG) {
    throw new Error(`Unexpected MongoDB opCode ${opCode}`);
  }
  const sectionKind = frame[20];
  if (sectionKind !== 0) {
    throw new Error(`Unsupported OP_MSG section kind ${sectionKind}`);
  }
  const body = decodeBsonAt(frame, 21, false).value;
  return { messageLength, requestId, responseTo, opCode, body };
}

export function md5Hex(input) {
  const bytes = enc.encode(input);
  const len = bytes.length;
  const paddedLen = (((len + 8) >> 6) + 1) << 6;
  const buf = new Uint8Array(paddedLen);
  buf.set(bytes);
  buf[len] = 0x80;
  const dv = new DataView(buf.buffer);
  dv.setUint32(paddedLen - 8, (len * 8) >>> 0, true);
  dv.setUint32(paddedLen - 4, Math.floor((len * 8) / 0x100000000), true);

  let a0 = 0x67452301;
  let b0 = 0xefcdab89;
  let c0 = 0x98badcfe;
  let d0 = 0x10325476;
  const s = [
    7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22,
    5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20,
    4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
    6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
  ];
  const K = new Uint32Array(64);
  for (let i = 0; i < 64; i++) K[i] = Math.floor(Math.abs(Math.sin(i + 1)) * 0x100000000) >>> 0;

  const M = new Uint32Array(16);
  for (let off = 0; off < paddedLen; off += 64) {
    for (let j = 0; j < 16; j++) M[j] = dv.getUint32(off + j * 4, true);
    let A = a0, B = b0, C = c0, D = d0;
    for (let i = 0; i < 64; i++) {
      let F, g;
      if (i < 16) { F = (B & C) | (~B & D); g = i; }
      else if (i < 32) { F = (D & B) | (~D & C); g = (5 * i + 1) & 15; }
      else if (i < 48) { F = B ^ C ^ D; g = (3 * i + 5) & 15; }
      else { F = C ^ (B | ~D); g = (7 * i) & 15; }
      const sum = (A + F + K[i] + M[g]) >>> 0;
      const rot = ((sum << s[i]) | (sum >>> (32 - s[i]))) >>> 0;
      A = D; D = C; C = B; B = (B + rot) >>> 0;
    }
    a0 = (a0 + A) >>> 0; b0 = (b0 + B) >>> 0; c0 = (c0 + C) >>> 0; d0 = (d0 + D) >>> 0;
  }
  const out = new Uint8Array(16);
  const odv = new DataView(out.buffer);
  odv.setUint32(0, a0, true); odv.setUint32(4, b0, true);
  odv.setUint32(8, c0, true); odv.setUint32(12, d0, true);
  return bytesToHex(out);
}

async function hmacDigest(hash, keyBytes, dataBytes) {
  const key = await crypto.subtle.importKey(
    "raw",
    keyBytes,
    { name: "HMAC", hash },
    false,
    ["sign"]
  );
  return new Uint8Array(await crypto.subtle.sign("HMAC", key, dataBytes));
}

export async function scramDeriveSaltedPassword(password, saltBytes, iterations, hash = "SHA-256") {
  const baseKey = await crypto.subtle.importKey(
    "raw",
    enc.encode(password),
    "PBKDF2",
    false,
    ["deriveBits"]
  );
  const bitLen = hash === "SHA-1" ? 160 : 256;
  const bits = await crypto.subtle.deriveBits(
    { name: "PBKDF2", hash, salt: saltBytes, iterations },
    baseKey,
    bitLen
  );
  return new Uint8Array(bits);
}

class MongoWireConn {
  constructor(socket) {
    this.socket = socket;
    this.writer = socket.writable.getWriter();
    this.reader = socket.readable.getReader();
    this.buf = new Uint8Array(0);
    this.reqId = 1;
  }

  async readExact(n) {
    while (this.buf.length < n) {
      const { value, done } = await this.reader.read();
      if (done || !value) throw new Error("MongoDB connection closed unexpectedly.");
      this.buf = concatBytes([this.buf, value]);
    }
    const out = this.buf.slice(0, n);
    this.buf = this.buf.slice(n);
    return out;
  }

  async command(dbName, doc) {
    const frame = encodeOpMsg(this.reqId++, { ...doc, $db: dbName });
    await this.writer.write(frame);
    const header = await this.readExact(4);
    const totalLen = new DataView(header.buffer).getInt32(0, true);
    const rest = await this.readExact(totalLen - 4);
    const parsed = decodeOpMsg(concatBytes([header, rest]));
    if (parsed.body.ok !== 1) {
      throw new Error(parsed.body.errmsg || `MongoDB command failed (code ${parsed.body.code || 0})`);
    }
    return parsed.body;
  }

  async authenticate(username, password, authSource, supportedMechs = []) {
    const useSha256 =
      supportedMechs.includes("SCRAM-SHA-256") && !supportedMechs.includes("SCRAM-SHA-1")
        ? true
        : supportedMechs.includes("SCRAM-SHA-256");
    const mechanism = useSha256 ? "SCRAM-SHA-256" : "SCRAM-SHA-1";
    const hash = useSha256 ? "SHA-256" : "SHA-1";
    const secretInput = useSha256 ? password : md5Hex(`${username}:mongo:${password}`);

    const nonceBytes = new Uint8Array(24);
    crypto.getRandomValues(nonceBytes);
    const clientNonce = bytesToBase64(nonceBytes);
    const safeUser = username.replace(/=/g, "=3D").replace(/,/g, "=2C");
    const clientFirstBare = `n=${safeUser},r=${clientNonce}`;
    const clientFirst = `n,,${clientFirstBare}`;

    const startRes = await this.command(authSource, {
      saslStart: 1,
      mechanism,
      payload: enc.encode(clientFirst),
      autoAuthorize: 1,
    });

    const serverFirst = dec.decode(startRes.payload);
    const kv = {};
    for (const part of serverFirst.split(",")) {
      const idx = part.indexOf("=");
      if (idx > 0) kv[part.slice(0, idx)] = part.slice(idx + 1);
    }
    const serverNonce = kv.r;
    const salt = base64ToBytes(kv.s);
    const iterations = Number.parseInt(kv.i, 10);
    if (!serverNonce || !serverNonce.startsWith(clientNonce) || !iterations) {
      throw new Error(`Invalid ${mechanism} server challenge.`);
    }

    const salted = await scramDeriveSaltedPassword(secretInput, salt, iterations, hash);
    const clientKey = await hmacDigest(hash, salted, enc.encode("Client Key"));
    const storedKey = new Uint8Array(await crypto.subtle.digest(hash, clientKey));
    const clientFinalNoProof = `c=biws,r=${serverNonce}`;
    const authMessage = `${clientFirstBare},${serverFirst},${clientFinalNoProof}`;
    const clientSig = await hmacDigest(hash, storedKey, enc.encode(authMessage));
    const proof = new Uint8Array(clientKey.length);
    for (let i = 0; i < proof.length; i++) proof[i] = clientKey[i] ^ clientSig[i];

    const contRes = await this.command(authSource, {
      saslContinue: 1,
      conversationId: startRes.conversationId,
      payload: enc.encode(`${clientFinalNoProof},p=${bytesToBase64(proof)}`),
    });

    if (!contRes.done) {
      await this.command(authSource, {
        saslContinue: 1,
        conversationId: startRes.conversationId,
        payload: new Uint8Array(0),
      });
    }
  }

  async close() {
    try {
      this.reader.releaseLock();
    } catch {}
    try {
      this.writer.releaseLock();
    } catch {}
    try {
      await this.socket.close();
    } catch {}
  }
}

async function openMongoPrimary(uri) {
  const cfg = parseMongoUri(uri);
  const { connect } = await import("cloudflare:sockets");

  const dial = async (host) => {
    const socket = connect(
      { hostname: host.hostname, port: host.port },
      { secureTransport: "on", allowHalfOpen: false }
    );
    return new MongoWireConn(socket);
  };

  let lastErr = null;
  let primaryHost = null;
  let mechs = [];
  const mechQuery = `${cfg.authSource}.${cfg.username}`;
  for (const host of cfg.hosts) {
    let conn = null;
    try {
      conn = await dial(host);
      const hello = await conn.command("admin", { hello: 1, saslSupportedMechs: mechQuery });
      mechs = Array.isArray(hello.saslSupportedMechs) ? hello.saslSupportedMechs : [];
      if (hello.isWritablePrimary || hello.ismaster) {
        await conn.authenticate(cfg.username, cfg.password, cfg.authSource, mechs);
        return { conn, dbName: cfg.database };
      }
      if (hello.primary) {
        const idx = hello.primary.lastIndexOf(":");
        primaryHost = {
          hostname: idx > 0 ? hello.primary.slice(0, idx) : hello.primary,
          port: idx > 0 ? Number.parseInt(hello.primary.slice(idx + 1), 10) || 27017 : 27017,
        };
      }
      await conn.close();
      if (primaryHost) break;
    } catch (e) {
      lastErr = e;
      if (conn) await conn.close();
    }
  }

  if (primaryHost) {
    const conn = await dial(primaryHost);
    try {
      await conn.authenticate(cfg.username, cfg.password, cfg.authSource, mechs);
      return { conn, dbName: cfg.database };
    } catch (e) {
      await conn.close();
      throw e;
    }
  }

  throw lastErr || new Error("No writable MongoDB Atlas primary reachable.");
}

async function withMongo(env, fn) {
  if (!env?.MONGODB_URI) {
    throw new Error("MONGODB_URI secret is not configured.");
  }
  const { conn, dbName } = await openMongoPrimary(env.MONGODB_URI);
  try {
    return await fn(conn, dbName);
  } finally {
    await conn.close();
  }
}

function json(data, status = 200) {
  return new Response(JSON.stringify(data), {
    status,
    headers: { "content-type": "application/json; charset=utf-8", ...CORS_HEADERS },
  });
}

async function readJson(request) {
  try {
    return await request.json();
  } catch {
    return null;
  }
}

async function handleGetFriends(conn, db, rawUsername) {
  const me = normalizeUsername(rawUsername);
  if (!me) return json({ ok: false, error: "Invalid username." }, 400);

  const friendsRes = await conn.command(db, {
    find: "friends",
    filter: { owner_lower: me.lower },
    limit: 200,
  });
  const friendRows = friendsRes.cursor?.firstBatch || [];

  const reqRes = await conn.command(db, {
    find: "friend_requests",
    filter: {
      status: "pending",
      $or: [{ to_lower: me.lower }, { from_lower: me.lower }],
    },
    sort: { created_at: -1 },
    limit: 100,
  });
  const reqRows = reqRes.cursor?.firstBatch || [];

  const friendLowers = friendRows.map((r) => r.friend_lower);
  let presDocs = [];
  if (friendLowers.length > 0) {
    const presRes = await conn.command(db, {
      find: "presence",
      filter: { username_lower: { $in: friendLowers } },
      limit: 200,
    });
    presDocs = presRes.cursor?.firstBatch || [];
  }
  const presMap = new Map(presDocs.map((p) => [p.username_lower, p]));
  const nowMs = Date.now();

  const friends = friendRows.map((r) => {
    const p = presMap.get(r.friend_lower);
    const online = isPresenceOnline(p, nowMs);
    return {
      username: p?.username || r.friend_username,
      uuid: p?.uuid || r.friend_uuid || "",
      online,
      playingInstance: online ? p?.instance_name || null : null,
      playingMcVersion: online ? p?.mc_version || null : null,
      playingServer: online ? p?.server_address || null : null,
      lastSeen: p?.updated_at ? new Date(p.updated_at).toISOString() : null,
      createdAt: r.created_at ? new Date(r.created_at).toISOString() : null,
    };
  });

  friends.sort((a, b) => Number(b.online) - Number(a.online) || a.username.localeCompare(b.username));

  const incoming = [];
  const outgoing = [];
  for (const r of reqRows) {
    const item = {
      id: String(r._id),
      fromUsername: r.from_username,
      toUsername: r.to_username,
      status: r.status,
      createdAt: r.created_at ? new Date(r.created_at).toISOString() : null,
    };
    if (r.to_lower === me.lower) incoming.push(item);
    else outgoing.push(item);
  }

  return json({ ok: true, backend: "mongodb", friends, incoming, outgoing });
}

async function handleFriendRequest(conn, db, body) {
  const check = validateRequestPair(body?.fromUsername, body?.toUsername);
  if (!check.ok) return json({ ok: false, error: check.error }, 400);
  const { from, to, pairKey } = check;
  const now = new Date();

  const existingFriend = await conn.command(db, {
    find: "friends",
    filter: { owner_lower: from.lower, friend_lower: to.lower },
    limit: 1,
  });
  if ((existingFriend.cursor?.firstBatch || []).length > 0) {
    return json({ ok: true, status: "already_friends" });
  }

  const existingReqRes = await conn.command(db, {
    find: "friend_requests",
    filter: { pair_key: pairKey, status: "pending" },
    limit: 1,
  });
  const existing = (existingReqRes.cursor?.firstBatch || [])[0];
  if (existing) {
    if (existing.from_lower === to.lower && existing.to_lower === from.lower) {
      await conn.command(db, {
        update: "friend_requests",
        updates: [
          {
            q: { _id: { $oid: existing._id } },
            u: { $set: { status: "accepted", updated_at: now } },
          },
        ],
      });
      await conn.command(db, {
        update: "friends",
        updates: [
          {
            q: { owner_lower: from.lower, friend_lower: to.lower },
            u: {
              $set: {
                owner_username: from.display,
                friend_username: existing.from_username || to.display,
                updated_at: now,
              },
              $setOnInsert: { created_at: now },
            },
            upsert: true,
          },
          {
            q: { owner_lower: to.lower, friend_lower: from.lower },
            u: {
              $set: {
                owner_username: existing.from_username || to.display,
                friend_username: from.display,
                updated_at: now,
              },
              $setOnInsert: { created_at: now },
            },
            upsert: true,
          },
        ],
      });
      return json({ ok: true, status: "accepted" });
    }
    return json({ ok: true, status: "pending" });
  }

  await conn.command(db, {
    update: "friend_requests",
    updates: [
      {
        q: { pair_key: pairKey },
        u: {
          $set: {
            pair_key: pairKey,
            from_lower: from.lower,
            from_username: from.display,
            to_lower: to.lower,
            to_username: to.display,
            status: "pending",
            created_at: now,
            updated_at: now,
          },
        },
        upsert: true,
      },
    ],
  });
  return json({ ok: true, status: "pending" });
}

async function handleFriendRespond(conn, db, body) {
  const me = normalizeUsername(body?.username);
  const accept = Boolean(body?.accept);
  const reqIdRaw = String(body?.requestId || "").trim();
  const fromRaw = body?.fromUsername ? normalizeUsername(body.fromUsername) : null;
  if (!me || (!reqIdRaw && !fromRaw)) {
    return json({ ok: false, error: "Invalid request parameters." }, 400);
  }

  let filter = null;
  if (reqIdRaw && OBJECT_ID_RE.test(reqIdRaw)) {
    filter = { _id: { $oid: reqIdRaw }, to_lower: me.lower, status: "pending" };
  } else if (fromRaw) {
    filter = { from_lower: fromRaw.lower, to_lower: me.lower, status: "pending" };
  } else {
    return json({ ok: false, error: "Invalid request identifier." }, 400);
  }

  const found = await conn.command(db, { find: "friend_requests", filter, limit: 1 });
  const reqDoc = (found.cursor?.firstBatch || [])[0];
  if (!reqDoc) return json({ ok: false, error: "Friend request not found." }, 404);

  const now = new Date();
  if (!accept) {
    await conn.command(db, {
      delete: "friend_requests",
      deletes: [{ q: { _id: { $oid: reqDoc._id } }, limit: 1 }],
    });
    return json({ ok: true, status: "declined" });
  }

  await conn.command(db, {
    update: "friend_requests",
    updates: [
      {
        q: { _id: { $oid: reqDoc._id } },
        u: { $set: { status: "accepted", updated_at: now } },
      },
    ],
  });
  await conn.command(db, {
    update: "friends",
    updates: [
      {
        q: { owner_lower: me.lower, friend_lower: reqDoc.from_lower },
        u: {
          $set: {
            owner_username: me.display,
            friend_username: reqDoc.from_username,
            updated_at: now,
          },
          $setOnInsert: { created_at: now },
        },
        upsert: true,
      },
      {
        q: { owner_lower: reqDoc.from_lower, friend_lower: me.lower },
        u: {
          $set: {
            owner_username: reqDoc.from_username,
            friend_username: me.display,
            updated_at: now,
          },
          $setOnInsert: { created_at: now },
        },
        upsert: true,
      },
    ],
  });
  return json({ ok: true, status: "accepted" });
}

async function handleFriendRemove(conn, db, body) {
  const me = normalizeUsername(body?.username);
  const target = normalizeUsername(body?.targetUsername);
  if (!me || !target) return json({ ok: false, error: "Invalid username." }, 400);

  const pairKey = buildPairKey(me.lower, target.lower);
  await conn.command(db, {
    delete: "friends",
    deletes: [
      {
        q: {
          $or: [
            { owner_lower: me.lower, friend_lower: target.lower },
            { owner_lower: target.lower, friend_lower: me.lower },
          ],
        },
        limit: 0,
      },
    ],
  });
  await conn.command(db, {
    delete: "friend_requests",
    deletes: [{ q: { pair_key: pairKey }, limit: 0 }],
  });
  return json({ ok: true });
}

async function handlePresence(conn, db, body) {
  const me = normalizeUsername(body?.username);
  if (!me) return json({ ok: false, error: "Invalid username." }, 400);

  const now = new Date();
  await conn.command(db, {
    update: "presence",
    updates: [
      {
        q: { username_lower: me.lower },
        u: {
          $set: {
            username_lower: me.lower,
            username: me.display,
            uuid: String(body?.uuid || "").slice(0, 64),
            online: body?.online !== false,
            instance_name: body?.instanceName ? String(body.instanceName).slice(0, 80) : null,
            mc_version: body?.mcVersion ? String(body.mcVersion).slice(0, 32) : null,
            server_address: body?.serverAddress ? String(body.serverAddress).slice(0, 128) : null,
            updated_at: now,
          },
        },
        upsert: true,
      },
    ],
  });
  return json({ ok: true });
}

export default {
  async fetch(request, env) {
    if (request.method === "OPTIONS") {
      return new Response(null, { status: 204, headers: CORS_HEADERS });
    }

    const url = new URL(request.url);
    const path = url.pathname.replace(/\/+$/, "") || "/";

    try {
      return await withMongo(env, async (conn, db) => {
        if (request.method === "GET" && (path === "/" || path === "/health")) {
          await conn.command(db, { ping: 1 });
          return json({ ok: true, service: "conquest-social", db });
        }
        if (request.method === "GET" && path === "/v1/friends") {
          return handleGetFriends(conn, db, url.searchParams.get("username"));
        }
        if (request.method === "POST" && path === "/v1/friends/request") {
          return handleFriendRequest(conn, db, await readJson(request));
        }
        if (request.method === "POST" && path === "/v1/friends/respond") {
          return handleFriendRespond(conn, db, await readJson(request));
        }
        if (request.method === "POST" && path === "/v1/friends/remove") {
          return handleFriendRemove(conn, db, await readJson(request));
        }
        if (request.method === "POST" && path === "/v1/presence") {
          return handlePresence(conn, db, await readJson(request));
        }
        return json({ ok: false, error: "Not found." }, 404);
      });
    } catch (err) {
      return json({ ok: false, error: String(err?.message || "Internal error") }, 500);
    }
  },
};
