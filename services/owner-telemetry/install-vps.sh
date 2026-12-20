#!/usr/bin/env bash
# One-command installer for Ubuntu / Debian Linux VPS (systemd + Node.js >= 18).
# Run as root or with sudo from inside `services/owner-telemetry/`.
set -euo pipefail

INSTALL_DIR="/opt/star-code-telemetry"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

if ! command -v node >/dev/null 2>&1; then
  echo "Error: Node.js (>= 18) is required. Install it first (e.g. curl -fsSL https://deb.nodesource.com/setup_22.x | sudo -E bash - && sudo apt-get install -y nodejs)."
  exit 1
fi

mkdir -p "${INSTALL_DIR}/data"
cp "${SCRIPT_DIR}/server.mjs" "${SCRIPT_DIR}/dashboard.html" "${INSTALL_DIR}/"

if [ ! -f "${INSTALL_DIR}/.env" ]; then
  ADMIN_KEY="$(openssl rand -hex 32 2>/dev/null || node -e "console.log(require('crypto').randomBytes(32).toString('hex'))")"
  cat > "${INSTALL_DIR}/.env" <<EOF
OWNER_ADMIN_KEY=${ADMIN_KEY}
GITHUB_REPO=hidesname/starcode
GITHUB_TOKEN=
TRUST_PROXY=1
COOKIE_SECURE=0
PORT=8787
HOST=127.0.0.1
DATA_DIR=${INSTALL_DIR}/data
EOF
  chmod 600 "${INSTALL_DIR}/.env"
  echo ""
  echo "=================================================================="
  echo "Generated your private OWNER_ADMIN_KEY (saved in ${INSTALL_DIR}/.env):"
  echo "  ${ADMIN_KEY}"
  echo "Keep this key secret! Use it to log into /owner and Star Code (Ctrl+Shift+O)."
  echo "=================================================================="
  echo ""
fi

cp "${SCRIPT_DIR}/star-telemetry.service" /etc/systemd/system/star-telemetry.service
systemctl daemon-reload
systemctl enable --now star-telemetry.service

echo "Star Code Owner Telemetry is running on http://127.0.0.1:8787"
echo "Point Caddy or Nginx to 127.0.0.1:8787 for HTTPS (see Caddyfile)."
echo "Check status with: systemctl status star-telemetry"
