# Star Code — Private Owner Telemetry & Analytics Service

A zero-dependency Node.js (>= 18) service you host on **your own VPS** to monitor Star Code downloads, active users, version adoption, and OS/channel split privately — while keeping telemetry minimal and strictly anonymous.

## What It Collects (and What It Never Collects)

Star Code clients only send a tiny anonymous heartbeat on startup and every 6 hours (strictly respecting Settings → Maintenance → **Anonymous usage telemetry** opt-out and the `DO_NOT_TRACK=1` env var):

```json
{
  "installId": "550e8400-e29b-41d4-a716-446655440000",
  "version": "0.2.0",
  "os": "windows",
  "arch": "x86_64",
  "channel": "stable",
  "event": "heartbeat"
}
```

- **Zero PII:** No emails, usernames, hostnames, file paths, prompts, models, API keys, or IP addresses are ever written to disk.
- **Live GitHub Release Stats:** Automatically fetches total release downloads, per-asset downloads, stars, forks, and open issues from the GitHub API (cached 5 minutes).
- **Private Owner Access:** `/owner` and `/api/owner/*` require your secret `OWNER_ADMIN_KEY` (verified with constant-time SHA-256 comparison and signed `HttpOnly; SameSite=Strict` cookies).

---

## Option A — Quick Deploy with Docker Compose (Recommended)

1. Copy this folder (`services/owner-telemetry/`) to your VPS.
2. Create `.env` from `.env.example` and generate a strong admin key:
   ```bash
   cp .env.example .env
   openssl rand -hex 32   # paste into OWNER_ADMIN_KEY inside .env
   ```
3. Start the container:
   ```bash
   docker compose up -d
   ```
4. Put it behind HTTPS using Caddy (`Caddyfile` included) or Nginx proxying to `127.0.0.1:8787`.

## Option B — Bare-Metal Linux VPS (`systemd`)

1. Ensure Node.js 18+ is installed on your VPS.
2. Run the included installer from inside `services/owner-telemetry/`:
   ```bash
   sudo bash install-vps.sh
   ```
3. It automatically generates a random `OWNER_ADMIN_KEY`, saves it to `/opt/star-code-telemetry/.env` (`chmod 600`), and starts `star-telemetry.service`.
4. Put HTTPS in front of `127.0.0.1:8787` (e.g., Caddy with the included `Caddyfile`). If exposing HTTPS, set `COOKIE_SECURE=1` in `/opt/star-code-telemetry/.env` and restart with `sudo systemctl restart star-telemetry`.

---

## Connect Your GitHub Releases & Star Code App

1. **Wire Official Builds to Your VPS (Private GitHub Secret):**
   - On GitHub → your repo → **Settings → Secrets and variables → Actions → New repository secret**:
   - Name: `STAR_CODE_TELEMETRY_URL`
   - Value: `https://stats.yourdomain.com` *(your public VPS URL — kept out of the public git repo!)*
   - Every future GitHub Actions build (`main` nightly + `v*` stable release) automatically bakes this endpoint into `Star Code.exe`.
2. **View From Your Browser Anywhere:**
   - Open `https://stats.yourdomain.com/owner` and sign in with your `OWNER_ADMIN_KEY`.
3. **View Inside Star Code (Hidden Owner Portal):**
   - Press **`Ctrl+Shift+O`** (or click the Star Code version badge 5 times in **Settings → About**).
   - Enter your server URL + `OWNER_ADMIN_KEY` (stored locally in your Windows Credential Manager — never visible to regular users).
