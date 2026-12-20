#!/usr/bin/env node
/**
 * Star Code — Private Owner Telemetry Collector & Analytics Dashboard
 *
 * Zero-dependency Node.js (>=18) service designed to run on your own VPS.
 * - Accepts strictly minimal, anonymous heartbeats on POST /v1/ping (no PII, no IP storage)
 * - Serves the private Owner Dashboard on GET /owner (password/key protected)
 * - Exposes authenticated analytics JSON/CSV on GET /api/owner/overview & /api/owner/export
 * - Combines anonymous install telemetry with live GitHub Release download counts
 */

import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import crypto from "node:crypto";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));

const PORT = Number.parseInt(process.env.PORT || "8787", 10);
const HOST = process.env.HOST || "0.0.0.0";
const DATA_DIR = path.resolve(process.env.DATA_DIR || path.join(__dirname, "data"));
const OWNER_ADMIN_KEY = (process.env.OWNER_ADMIN_KEY || "").trim();
const GITHUB_REPO = (process.env.GITHUB_REPO || "hidesname/starcode").trim();
const GITHUB_TOKEN = (process.env.GITHUB_TOKEN || "").trim();
const TRUST_PROXY = /^(1|true|yes)$/i.test(process.env.TRUST_PROXY || "");
const COOKIE_SECURE = /^(1|true|yes)$/i.test(process.env.COOKIE_SECURE || "");

const STATE_FILE = path.join(DATA_DIR, "state.json");
const EVENTS_FILE = path.join(DATA_DIR, "events.ndjson");
const DASHBOARD_HTML_PATH = path.join(__dirname, "dashboard.html");

const SESSION_COOKIE = "star_owner_session";
const SESSION_TTL_MS = 7 * 24 * 3600 * 1000;
const GITHUB_CACHE_TTL_MS = 5 * 60 * 1000;
const MAX_BODY_BYTES = 8 * 1024;

fs.mkdirSync(DATA_DIR, { recursive: true });

// ───────────────────── State & Persistence ─────────────────────

/** @type {{ installs: Record<string, { firstSeen: string, lastSeen: string, version: string, os: string, arch: string, channel: string, pings: number }>, daily: Record<string, { active: string[], newInstalls: string[] }> }} */
let store = { installs: {}, daily: {} };
let saveTimer = null;

function utcDay(date = new Date()) {
  return date.toISOString().slice(0, 10);
}

function applyPingToStore(rec) {
  const { installId, version, os, arch, channel, ts } = rec;
  const day = ts.slice(0, 10);
  const existing = store.installs[installId];
  const isNew = !existing;

  if (existing) {
    if (ts < existing.firstSeen) existing.firstSeen = ts;
    if (ts >= existing.lastSeen) {
      existing.lastSeen = ts;
      existing.version = version;
      existing.os = os;
      existing.arch = arch;
      existing.channel = channel;
    }
    existing.pings = (existing.pings || 0) + 1;
  } else {
    store.installs[installId] = {
      firstSeen: ts,
      lastSeen: ts,
      version,
      os,
      arch,
      channel,
      pings: 1,
    };
  }

  if (!store.daily[day]) {
    store.daily[day] = { active: [], newInstalls: [] };
  }
  const bucket = store.daily[day];
  if (!bucket.active.includes(installId)) bucket.active.push(installId);
  if (isNew && !bucket.newInstalls.includes(installId)) bucket.newInstalls.push(installId);
}

function pruneOldDailyBuckets() {
  const cutoff = new Date(Date.now() - 120 * 24 * 3600 * 1000).toISOString().slice(0, 10);
  for (const day of Object.keys(store.daily)) {
    if (day < cutoff) delete store.daily[day];
  }
}

function persistStateNow() {
  pruneOldDailyBuckets();
  const tmp = `${STATE_FILE}.tmp.${process.pid}`;
  fs.writeFileSync(tmp, JSON.stringify(store), "utf8");
  fs.renameSync(tmp, STATE_FILE);
}

function schedulePersist() {
  if (saveTimer) return;
  saveTimer = setTimeout(() => {
    saveTimer = null;
    try {
      persistStateNow();
    } catch (err) {
      console.error("[owner-telemetry] failed to persist state:", err.message);
    }
  }, 1500);
}

function loadStore() {
  if (fs.existsSync(STATE_FILE)) {
    try {
      const parsed = JSON.parse(fs.readFileSync(STATE_FILE, "utf8"));
      if (parsed && typeof parsed === "object" && parsed.installs && parsed.daily) {
        store = parsed;
        return;
      }
    } catch (err) {
      console.warn("[owner-telemetry] state.json corrupted, rebuilding from events.ndjson:", err.message);
    }
  }
  if (fs.existsSync(EVENTS_FILE)) {
    const raw = fs.readFileSync(EVENTS_FILE, "utf8");
    for (const line of raw.split("\n")) {
      const trimmed = line.trim();
      if (!trimmed) continue;
      try {
        const rec = JSON.parse(trimmed);
        if (rec && rec.installId && rec.ts) applyPingToStore(rec);
      } catch {
        // skip malformed line
      }
    }
    persistStateNow();
  }
}

loadStore();

// ───────────────────── Security & Auth (Zero IP Persistence) ─────────────────────

function sha256Buf(str) {
  return crypto.createHash("sha256").update(String(str)).digest();
}

function safeKeyEqual(candidate, expected) {
  if (!candidate || !expected) return false;
  return crypto.timingSafeEqual(sha256Buf(candidate), sha256Buf(expected));
}

function signSession(expiresAtMs) {
  const payload = String(expiresAtMs);
  const sig = crypto
    .createHmac("sha256", sha256Buf(`star-owner-session:${OWNER_ADMIN_KEY}`))
    .update(payload)
    .digest("base64url");
  return `${payload}.${sig}`;
}

function verifySessionCookie(token) {
  if (!token || !OWNER_ADMIN_KEY) return false;
  const parts = String(token).split(".");
  if (parts.length !== 2) return false;
  const exp = Number.parseInt(parts[0], 10);
  if (!Number.isFinite(exp) || exp < Date.now()) return false;
  const expected = signSession(exp);
  return safeKeyEqual(token, expected);
}

function parseCookies(req) {
  const out = {};
  const header = req.headers.cookie || "";
  for (const part of header.split(";")) {
    const idx = part.indexOf("=");
    if (idx <= 0) continue;
    const k = part.slice(0, idx).trim();
    const v = part.slice(idx + 1).trim();
    if (k) out[k] = decodeURIComponent(v);
  }
  return out;
}

function isAuthorizedOwner(req) {
  if (!OWNER_ADMIN_KEY) return false;
  const auth = req.headers.authorization || "";
  if (auth.startsWith("Bearer ")) {
    const token = auth.slice(7).trim();
    if (safeKeyEqual(token, OWNER_ADMIN_KEY)) return true;
  }
  const cookies = parseCookies(req);
  if (cookies[SESSION_COOKIE] && verifySessionCookie(cookies[SESSION_COOKIE])) {
    return true;
  }
  return false;
}

// Volatile in-memory rate limiter (IPs are NEVER written to disk or logged)
const rateBuckets = new Map();
function checkRateLimit(bucketKey, maxCount, windowMs) {
  const now = Date.now();
  let entry = rateBuckets.get(bucketKey);
  if (!entry || entry.resetAt <= now) {
    entry = { count: 0, resetAt: now + windowMs };
    rateBuckets.set(bucketKey, entry);
  }
  entry.count += 1;
  if (rateBuckets.size > 4096) {
    for (const [k, v] of rateBuckets.entries()) {
      if (v.resetAt <= now) rateBuckets.delete(k);
    }
  }
  return entry.count <= maxCount;
}

function clientIpForRateLimit(req) {
  if (TRUST_PROXY && req.headers["x-forwarded-for"]) {
    return String(req.headers["x-forwarded-for"]).split(",")[0].trim();
  }
  return req.socket?.remoteAddress || "unknown";
}

// ───────────────────── GitHub Release Metrics (Cached 5 min) ─────────────────────

let githubCache = { fetchedAt: 0, data: null };

async function fetchGithubMetrics(force = false) {
  if (!force && githubCache.data && Date.now() - githubCache.fetchedAt < GITHUB_CACHE_TTL_MS) {
    return githubCache.data;
  }
  const headers = {
    Accept: "application/vnd.github+json",
    "X-GitHub-Api-Version": "2022-11-28",
    "User-Agent": "star-code-owner-telemetry/1.0",
  };
  if (GITHUB_TOKEN) headers.Authorization = `Bearer ${GITHUB_TOKEN}`;

  try {
    const [repoRes, relRes] = await Promise.all([
      fetch(`https://api.github.com/repos/${GITHUB_REPO}`, { headers, signal: AbortSignal.timeout(10_000) }),
      fetch(`https://api.github.com/repos/${GITHUB_REPO}/releases?per_page=30`, { headers, signal: AbortSignal.timeout(10_000) }),
    ]);

    const repoJson = repoRes.ok ? await repoRes.json() : {};
    const relJson = relRes.ok ? await relRes.json() : [];

    let totalDownloads = 0;
    const releases = (Array.isArray(relJson) ? relJson : []).map((rel) => {
      const assets = (Array.isArray(rel.assets) ? rel.assets : []).map((a) => {
        const downloads = Number(a.download_count || 0);
        return {
          name: String(a.name || ""),
          downloads,
          size: Number(a.size || 0),
        };
      });
      const downloads = assets.reduce((sum, a) => sum + a.downloads, 0);
      totalDownloads += downloads;
      return {
        tag: String(rel.tag_name || ""),
        name: String(rel.name || rel.tag_name || ""),
        prerelease: Boolean(rel.prerelease),
        publishedAt: rel.published_at || null,
        url: rel.html_url || null,
        downloads,
        assets,
      };
    });

    const data = {
      repo: GITHUB_REPO,
      stars: Number(repoJson.stargazers_count || 0),
      forks: Number(repoJson.forks_count || 0),
      watchers: Number(repoJson.subscribers_count || 0),
      openIssues: Number(repoJson.open_issues_count || 0),
      totalDownloads,
      releases,
      fetchedAt: new Date().toISOString(),
    };
    githubCache = { fetchedAt: Date.now(), data };
    return data;
  } catch (err) {
    if (githubCache.data) return githubCache.data;
    return {
      repo: GITHUB_REPO,
      stars: 0,
      forks: 0,
      watchers: 0,
      openIssues: 0,
      totalDownloads: 0,
      releases: [],
      error: err.message,
      fetchedAt: new Date().toISOString(),
    };
  }
}

// ───────────────────── Analytics Aggregation ─────────────────────

function maskInstallId(id) {
  if (id.length <= 10) return id;
  return `${id.slice(0, 6)}…${id.slice(-4)}`;
}

function buildOverview(github) {
  const now = Date.now();
  const ms15m = 15 * 60 * 1000;
  const ms6h = 6.5 * 3600 * 1000;
  const ms24h = 24 * 3600 * 1000;
  const ms7d = 7 * 24 * 3600 * 1000;
  const ms30d = 30 * 24 * 3600 * 1000;

  const installs = Object.entries(store.installs);
  const totalInstalls = installs.length;

  let active15m = 0;
  let activeNow = 0;
  let dau = 0;
  let wau = 0;
  let mau = 0;
  let newToday = 0;
  let new7d = 0;

  const versionMap = new Map();
  const osMap = new Map();
  const channelMap = new Map();
  const todayStr = utcDay(new Date(now));

  for (const [, info] of installs) {
    const lastMs = Date.parse(info.lastSeen || "");
    const firstMs = Date.parse(info.firstSeen || "");
    if (Number.isFinite(lastMs)) {
      const age = now - lastMs;
      if (age <= ms15m) active15m += 1;
      if (age <= ms6h) activeNow += 1;
      if (age <= ms24h) dau += 1;
      if (age <= ms7d) wau += 1;
      if (age <= ms30d) mau += 1;
    }
    if ((info.firstSeen || "").slice(0, 10) === todayStr) newToday += 1;
    if (Number.isFinite(firstMs) && now - firstMs <= ms7d) new7d += 1;

    const ver = info.version || "unknown";
    versionMap.set(ver, (versionMap.get(ver) || 0) + 1);

    const osKey = `${info.os || "unknown"} / ${info.arch || "unknown"}`;
    osMap.set(osKey, (osMap.get(osKey) || 0) + 1);

    const ch = info.channel || "stable";
    channelMap.set(ch, (channelMap.get(ch) || 0) + 1);
  }

  const toBreakdown = (map, keyName) =>
    [...map.entries()]
      .sort((a, b) => b[1] - a[1])
      .map(([label, count]) => ({
        [keyName]: label,
        count,
        percent: totalInstalls > 0 ? Math.round((count / totalInstalls) * 1000) / 10 : 0,
      }));

  const daily30d = [];
  for (let i = 29; i >= 0; i -= 1) {
    const d = utcDay(new Date(now - i * 24 * 3600 * 1000));
    const b = store.daily[d];
    daily30d.push({
      date: d,
      active: b ? b.active.length : 0,
      newInstalls: b ? b.newInstalls.length : 0,
    });
  }

  const recentInstalls = installs
    .sort((a, b) => String(b[1].lastSeen || "").localeCompare(String(a[1].lastSeen || "")))
    .slice(0, 25)
    .map(([id, info]) => ({
      installId: maskInstallId(id),
      version: info.version,
      os: info.os,
      arch: info.arch,
      channel: info.channel,
      pings: info.pings,
      firstSeen: info.firstSeen,
      lastSeen: info.lastSeen,
    }));

  return {
    generatedAt: new Date(now).toISOString(),
    kpis: {
      totalDownloads: github.totalDownloads || 0,
      totalInstalls,
      activeNow,
      active15m,
      dau,
      wau,
      mau,
      newToday,
      new7d,
      stars: github.stars || 0,
      forks: github.forks || 0,
      openIssues: github.openIssues || 0,
    },
    daily30d,
    versions: toBreakdown(versionMap, "version"),
    os: toBreakdown(osMap, "label"),
    channels: toBreakdown(channelMap, "channel"),
    recentInstalls,
    github,
  };
}

// ───────────────────── HTTP Helpers ─────────────────────

function sendJson(res, status, obj, extraHeaders = {}) {
  const body = JSON.stringify(obj);
  res.writeHead(status, {
    "Content-Type": "application/json; charset=utf-8",
    "Cache-Control": "no-store",
    "X-Content-Type-Options": "nosniff",
    "X-Frame-Options": "DENY",
    "Referrer-Policy": "no-referrer",
    ...extraHeaders,
  });
  res.end(body);
}

function readJsonBody(req) {
  return new Promise((resolve, reject) => {
    let size = 0;
    const chunks = [];
    req.on("data", (chunk) => {
      size += chunk.length;
      if (size > MAX_BODY_BYTES) {
        reject(Object.assign(new Error("Payload too large"), { status: 413 }));
        req.destroy();
        return;
      }
      chunks.push(chunk);
    });
    req.on("end", () => {
      try {
        const raw = Buffer.concat(chunks).toString("utf8").trim();
        resolve(raw ? JSON.parse(raw) : {});
      } catch {
        reject(Object.assign(new Error("Invalid JSON body"), { status: 400 }));
      }
    });
    req.on("error", reject);
  });
}

function cleanToken(val, maxLen = 40) {
  const s = String(val || "").trim();
  if (!s || s.length > maxLen) return null;
  if (!/^[a-zA-Z0-9._+-]+$/.test(s)) return null;
  return s;
}

// ───────────────────── Server ─────────────────────

const server = http.createServer(async (req, res) => {
  const url = new URL(req.url || "/", `http://${req.headers.host || "localhost"}`);
  const method = (req.method || "GET").toUpperCase();
  const pathname = url.pathname;

  // Health check
  if (method === "GET" && pathname === "/health") {
    return sendJson(res, 200, {
      ok: true,
      service: "star-code-owner-telemetry",
      uptimeSec: Math.round(process.uptime()),
      ownerKeyConfigured: Boolean(OWNER_ADMIN_KEY),
    });
  }

  // Minimal anonymous telemetry ingest
  if (method === "POST" && pathname === "/v1/ping") {
    const ip = clientIpForRateLimit(req);
    if (!checkRateLimit(`ping:${ip}`, 30, 60_000)) {
      return sendJson(res, 429, { error: "Rate limit exceeded" });
    }
    let body;
    try {
      body = await readJsonBody(req);
    } catch (err) {
      return sendJson(res, err.status || 400, { error: err.message });
    }

    const installId = String(body.installId || "").trim();
    if (!/^[a-zA-Z0-9-]{16,64}$/.test(installId)) {
      return sendJson(res, 400, { error: "Invalid installId" });
    }
    const version = cleanToken(body.version, 32) || "unknown";
    const osName = cleanToken(body.os, 24) || "unknown";
    const arch = cleanToken(body.arch, 24) || "unknown";
    const channel = body.channel === "nightly" ? "nightly" : "stable";
    const event = body.event === "startup" ? "startup" : "heartbeat";

    const rec = {
      ts: new Date().toISOString(),
      installId,
      version,
      os: osName,
      arch,
      channel,
      event,
    };

    try {
      fs.appendFileSync(EVENTS_FILE, `${JSON.stringify(rec)}\n`, "utf8");
      applyPingToStore(rec);
      schedulePersist();
    } catch (err) {
      console.error("[owner-telemetry] write error:", err.message);
      return sendJson(res, 500, { error: "Storage error" });
    }
    return sendJson(res, 202, { ok: true });
  }

  // Private Owner Web Dashboard UI
  if (method === "GET" && (pathname === "/" || pathname === "/owner" || pathname === "/owner/")) {
    try {
      const html = fs.readFileSync(DASHBOARD_HTML_PATH, "utf8");
      res.writeHead(200, {
        "Content-Type": "text/html; charset=utf-8",
        "Cache-Control": "no-store",
        "X-Content-Type-Options": "nosniff",
        "X-Frame-Options": "DENY",
        "Referrer-Policy": "no-referrer",
      });
      return res.end(html);
    } catch (err) {
      return sendJson(res, 500, { error: "Dashboard UI missing" });
    }
  }

  // Owner session status check
  if (method === "GET" && pathname === "/api/owner/session") {
    return sendJson(res, 200, {
      configured: Boolean(OWNER_ADMIN_KEY),
      authenticated: isAuthorizedOwner(req),
      repo: GITHUB_REPO,
    });
  }

  // Owner login (sets signed HttpOnly cookie)
  if (method === "POST" && pathname === "/api/owner/login") {
    if (!OWNER_ADMIN_KEY) {
      return sendJson(res, 503, { error: "OWNER_ADMIN_KEY is not configured on this server." });
    }
    const ip = clientIpForRateLimit(req);
    if (!checkRateLimit(`login:${ip}`, 15, 15 * 60_000)) {
      return sendJson(res, 429, { error: "Too many login attempts. Wait 15 minutes." });
    }
    let body;
    try {
      body = await readJsonBody(req);
    } catch (err) {
      return sendJson(res, err.status || 400, { error: err.message });
    }
    if (!safeKeyEqual(String(body.adminKey || "").trim(), OWNER_ADMIN_KEY)) {
      return sendJson(res, 401, { error: "Invalid owner admin key." });
    }
    const token = signSession(Date.now() + SESSION_TTL_MS);
    const isHttps =
      COOKIE_SECURE || String(req.headers["x-forwarded-proto"] || "").toLowerCase() === "https";
    const cookie = `${SESSION_COOKIE}=${encodeURIComponent(token)}; Path=/; HttpOnly; SameSite=Strict; Max-Age=${Math.floor(SESSION_TTL_MS / 1000)}${isHttps ? "; Secure" : ""}`;
    return sendJson(res, 200, { ok: true }, { "Set-Cookie": cookie });
  }

  // Owner logout
  if (method === "POST" && pathname === "/api/owner/logout") {
    const cookie = `${SESSION_COOKIE}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0`;
    return sendJson(res, 200, { ok: true }, { "Set-Cookie": cookie });
  }

  // Authenticated Owner Analytics Overview
  if (method === "GET" && pathname === "/api/owner/overview") {
    if (!OWNER_ADMIN_KEY) {
      return sendJson(res, 503, { error: "OWNER_ADMIN_KEY is not configured on this server." });
    }
    if (!isAuthorizedOwner(req)) {
      return sendJson(res, 401, { error: "Unauthorized" });
    }
    const forceRefresh = url.searchParams.get("refresh") === "1";
    const github = await fetchGithubMetrics(forceRefresh);
    return sendJson(res, 200, buildOverview(github));
  }

  // Authenticated Owner Export (JSON or CSV)
  if (method === "GET" && pathname === "/api/owner/export") {
    if (!OWNER_ADMIN_KEY || !isAuthorizedOwner(req)) {
      return sendJson(res, 401, { error: "Unauthorized" });
    }
    const format = (url.searchParams.get("format") || "json").toLowerCase();
    const github = await fetchGithubMetrics(false);
    const overview = buildOverview(github);
    if (format === "csv") {
      const lines = ["date,daily_active_installs,new_installs"];
      for (const row of overview.daily30d) {
        lines.push(`${row.date},${row.active},${row.newInstalls}`);
      }
      res.writeHead(200, {
        "Content-Type": "text/csv; charset=utf-8",
        "Content-Disposition": `attachment; filename="star-code-analytics-${utcDay()}.csv"`,
        "Cache-Control": "no-store",
      });
      return res.end(lines.join("\n") + "\n");
    }
    res.writeHead(200, {
      "Content-Type": "application/json; charset=utf-8",
      "Content-Disposition": `attachment; filename="star-code-analytics-${utcDay()}.json"`,
      "Cache-Control": "no-store",
    });
    return res.end(JSON.stringify(overview, null, 2));
  }

  return sendJson(res, 404, { error: "Not found" });
});

function shutdown() {
  if (saveTimer) {
    clearTimeout(saveTimer);
    saveTimer = null;
  }
  try {
    persistStateNow();
  } catch {
    // ignore on exit
  }
  server.close(() => process.exit(0));
}

process.on("SIGINT", shutdown);
process.on("SIGTERM", shutdown);

server.listen(PORT, HOST, () => {
  console.log(
    `[star-code-owner-telemetry] listening on http://${HOST}:${PORT} (data: ${DATA_DIR}, repo: ${GITHUB_REPO}, auth: ${OWNER_ADMIN_KEY ? "enabled" : "MISSING OWNER_ADMIN_KEY"})`
  );
});
