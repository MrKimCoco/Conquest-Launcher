import fs from "node:fs";
import path from "node:path";
import crypto from "node:crypto";

const BASE_URL = (process.env.CONQUEST_WEB_URL || "https://www.conquestmc.top").replace(/\/+$/, "");
const ADMIN_TOKEN = (process.env.CONQUEST_ADMIN_TOKEN || "").trim();
const CHUNK_SIZE = 4 * 1024 * 1024;

function parseArgs(argv) {
  const out = {};
  for (let i = 0; i < argv.length; i++) {
    const k = argv[i];
    if (k.startsWith("--") && i + 1 < argv.length) {
      out[k.slice(2)] = argv[++i];
    }
  }
  return out;
}

async function fetchWithRetry(url, init, attempts = 4) {
  let lastErr;
  for (let attempt = 1; attempt <= attempts; attempt++) {
    try {
      const res = await fetch(url, init);
      if (res.ok || (res.status >= 400 && res.status < 500)) {
        return res;
      }
      lastErr = new Error(`HTTP ${res.status}: ${await res.text()}`);
    } catch (err) {
      lastErr = err;
    }
    if (attempt < attempts) {
      await new Promise((r) => setTimeout(r, 1200 * attempt));
    }
  }
  throw lastErr;
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  const version = (args.version || "").trim().replace(/^v/i, "");
  const dir = args.dir ? path.resolve(args.dir) : "";
  if (!version || !dir || !fs.existsSync(dir)) {
    throw new Error("Usage: node scripts/publish-release.mjs --version <semver> --dir <artifacts-dir>");
  }
  if (!ADMIN_TOKEN) {
    console.log("CONQUEST_ADMIN_TOKEN not set; skipping conquestmc.top upload.");
    return;
  }

  const loginRes = await fetchWithRetry(`${BASE_URL}/api/admin/login`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ token: ADMIN_TOKEN }),
  });
  if (!loginRes.ok) {
    throw new Error(`Admin login failed: ${loginRes.status}`);
  }
  const cookie = (loginRes.headers.get("set-cookie") || "").split(";")[0];
  console.log("Authenticated with conquestmc.top admin API.");

  const targets = [
    { platform: "windows-x64", filename: `ConquestLauncher-${version}.exe` },
    { platform: "windows-setup", filename: `ConquestLauncher-${version}-setup.exe` },
    { platform: "macos-universal", filename: `ConquestLauncher-${version}-macos-universal.dmg` },
    { platform: "linux-x64", filename: `ConquestLauncher-${version}-linux-x64.AppImage` },
    { platform: "linux-deb", filename: `ConquestLauncher-${version}-linux-x64.deb` },
  ];

  const changelogEn =
    args.changelogEn ||
    `Conquest Launcher ${version}: Cross-platform desktop release for Windows, macOS Universal (Apple Silicon and Intel), and Linux (AppImage and DEB) with Java Edition, Horizon Rust Nightly, Discord Rich Presence, and OS-native auto-updates.`;
  const changelogVi =
    args.changelogVi ||
    `Conquest Launcher ${version}: Phiên bản đa nền tảng chính thức cho Windows, macOS Universal (Apple Silicon và Intel), và Linux (AppImage và DEB) hỗ trợ đầy đủ Java Edition, Horizon Rust Nightly, Discord Rich Presence và tự động cập nhật theo từng hệ điều hành.`;

  const published = [];
  for (const t of targets) {
    const fullPath = path.join(dir, t.filename);
    if (!fs.existsSync(fullPath)) {
      console.log(`Skipping ${t.platform}: ${t.filename} not present in ${dir}`);
      continue;
    }
    const data = fs.readFileSync(fullPath);
    const sha256 = crypto.createHash("sha256").update(data).digest("hex").toUpperCase();
    const totalChunks = Math.ceil(data.length / CHUNK_SIZE);
    const prefix = `launcher-${version}-${t.platform}`.replace(/[^a-zA-Z0-9._-]/g, "_").slice(0, 48);

    console.log(`Uploading ${t.platform} (${t.filename}, ${data.length} bytes, ${totalChunks} chunks)...`);
    for (let i = 0; i < totalChunks; i++) {
      const slice = data.subarray(i * CHUNK_SIZE, Math.min(data.length, (i + 1) * CHUNK_SIZE));
      const up = await fetchWithRetry(
        `${BASE_URL}/api/admin/upload-chunk?prefix=${encodeURIComponent(prefix)}&index=${i}`,
        {
          method: "PUT",
          headers: { "Content-Type": "application/octet-stream", Cookie: cookie },
          body: slice,
        }
      );
      if (!up.ok) {
        throw new Error(`Chunk ${i} upload failed for ${t.platform}: ${up.status} ${await up.text()}`);
      }
    }

    const reg = await fetchWithRetry(`${BASE_URL}/api/admin/releases`, {
      method: "POST",
      headers: { "Content-Type": "application/json", Cookie: cookie },
      body: JSON.stringify({
        product: "launcher",
        platform: t.platform,
        version,
        mcVersion: "1.20.1 - 26.3",
        filename: t.filename,
        sizeBytes: data.length,
        sha256,
        storageMode: "kv_chunks",
        kvPrefix: prefix,
        chunkCount: totalChunks,
        isLatest: true,
        changelogEn,
        changelogVi,
      }),
    });
    const regJson = await reg.json();
    if (!reg.ok || !regJson.ok) {
      throw new Error(`Register failed for ${t.platform}: ${JSON.stringify(regJson)}`);
    }

    const head = await fetchWithRetry(
      `${BASE_URL}/api/public/launcher/download?platform=${encodeURIComponent(t.platform)}`,
      { method: "HEAD" }
    );
    const liveSha = (head.headers.get("x-content-sha256") || "").toUpperCase();
    if (head.status !== 200 || liveSha !== sha256) {
      throw new Error(`Live verification failed for ${t.platform}: status=${head.status} sha=${liveSha}`);
    }
    console.log(`Verified ${t.platform}: id=${regJson.id} status=200 sha=${sha256.slice(0, 12)}...`);
    published.push(t.platform);
  }

  if (published.length === 0) {
    throw new Error(`No release artifacts found in ${dir} for version ${version}`);
  }
  console.log(`Published platforms: ${published.join(", ")}`);
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
