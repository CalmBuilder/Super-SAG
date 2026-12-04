#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
CALLER_DIR="$PWD"
CLI="$ROOT_DIR/src-tauri/bin/development/sag"
WEB_HOST="${SAG_WEB_HOST:-0.0.0.0}"
WEB_PORT="${SAG_WEB_PORT:-8167}"
DATA_DIR="${SAG_DATA_DIR:-${SAG_DESKTOP_DATA_DIR:-$ROOT_DIR/.local/super-sag-web}}"
if [[ "$DATA_DIR" != /* ]]; then
  DATA_DIR="$CALLER_DIR/$DATA_DIR"
fi
export SAG_DATA_DIR="$DATA_DIR"
umask 077
cd "$ROOT_DIR"

usage() {
  cat <<'EOF'
Usage: ./app.sh [start|stop|restart|status|code|build]

  start    Start the web service (default; build it first if necessary)
  stop     Stop the web service and its backend
  restart  Restart the backend and web service without rebuilding
  status   Show the web service status and addresses
  code     Show the web access code
  build    Build the current source; stop the backend first

SAG_WEB_HOST defaults to 0.0.0.0; SAG_WEB_PORT defaults to 8167.
SAG_DATA_DIR selects the data directory (default: .local/super-sag-web).
EOF
}

require_cli() {
  if [[ ! -x "$CLI" ]]; then
    echo "Web CLI 尚未构建，请先运行 ./app.sh start 或 ./app.sh build。" >&2
    exit 1
  fi
}

backend_running() {
  local status
  status="$("$CLI" service status)" || return 2
  [[ "$status" == \{* ]]
}

build() {
  if [[ -x "$CLI" ]]; then
    if backend_running; then
      echo "后台服务正在运行，请先执行 ./app.sh stop 再构建。" >&2
      exit 1
    else
      local result=$?
      if (( result != 1 )); then exit "$result"; fi
    fi
  fi
  if [[ ! -f node_modules/vite/bin/vite.js ]]; then
    echo "缺少前端依赖，请先在仓库根目录执行 npm ci。" >&2
    exit 1
  fi
  if ! command -v cargo >/dev/null 2>&1; then
    echo "找不到 cargo，请先安装 Rust 构建工具。" >&2
    exit 1
  fi
  echo "正在构建 Web 页面和开发版 CLI，首次构建可能需要一段时间……"
  npm run build:importer
  env -u SAG_WEB_DIST npm run build:cli:dev
}

validate_port() {
  if [[ ! "$WEB_PORT" =~ ^[0-9]{1,5}$ ]] || (( 10#$WEB_PORT < 1 || 10#$WEB_PORT > 65535 )); then
    echo "SAG_WEB_PORT 必须是 1 到 65535 之间的端口号。" >&2
    exit 1
  fi
}

start() {
  validate_port
  if [[ ! -x "$CLI" ]]; then build; fi
  if [[ ! -f "$SAG_DATA_DIR/http-api.json" ]]; then
    "$CLI" api web access-code on >/dev/null
  fi
  "$CLI" api web start --host "$WEB_HOST" --port "$((10#$WEB_PORT))"
  echo "数据目录：$SAG_DATA_DIR"
  echo "查看网页访问码：./app.sh code"
}

case "${1:-start}" in
  start)
    [[ $# -le 1 ]] || { usage >&2; exit 2; }
    start
    ;;
  stop)
    [[ $# -le 1 ]] || { usage >&2; exit 2; }
    require_cli
    if backend_running; then
      "$CLI" api web stop >/dev/null
      "$CLI" service stop
    else
      result=$?
      if (( result != 1 )); then exit "$result"; fi
      echo "Super-SAG 后台服务未运行。"
    fi
    ;;
  restart)
    [[ $# -le 1 ]] || { usage >&2; exit 2; }
    validate_port
    if [[ -x "$CLI" ]]; then
      if backend_running; then
        "$CLI" service stop
      else
        result=$?
        if (( result != 1 )); then exit "$result"; fi
      fi
    fi
    start
    ;;
  status)
    [[ $# -le 1 ]] || { usage >&2; exit 2; }
    require_cli
    "$CLI" api status
    echo "数据目录：$SAG_DATA_DIR"
    ;;
  code)
    [[ $# -le 1 ]] || { usage >&2; exit 2; }
    require_cli
    if backend_running; then
      :
    else
      result=$?
      if (( result != 1 )); then exit "$result"; fi
      echo "后台服务未运行，请先执行 ./app.sh start。" >&2
      exit 1
    fi
    "$CLI" api web code
    ;;
  build)
    [[ $# -le 1 ]] || { usage >&2; exit 2; }
    build
    ;;
  -h|--help|help)
    usage
    ;;
  *)
    usage >&2
    exit 2
    ;;
esac
