#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
CALLER_DIR="$PWD"
CLI="$ROOT_DIR/src-tauri/bin/development/sag"
if [[ -f "$ROOT_DIR/bundle-info.json" ]]; then
  CLI="$ROOT_DIR/src-tauri/bin/sag"
fi
WEB_HOST="${SAG_WEB_HOST:-0.0.0.0}"
WEB_PORT="${SAG_WEB_PORT:-8167}"
DATA_DIR="${SAG_DATA_DIR:-${SAG_DESKTOP_DATA_DIR:-$ROOT_DIR/.local/super-sag-web}}"
ENTERPRISE_DATA_DIR="${SAG_ENTERPRISE_DATA_DIR:-$ROOT_DIR/.local/super-sag-enterprise}"
if [[ "$DATA_DIR" != /* ]]; then
  DATA_DIR="$CALLER_DIR/$DATA_DIR"
fi
if [[ "$ENTERPRISE_DATA_DIR" != /* ]]; then
  ENTERPRISE_DATA_DIR="$CALLER_DIR/$ENTERPRISE_DATA_DIR"
fi
export SAG_DATA_DIR="$DATA_DIR"
umask 077
cd "$ROOT_DIR"

usage() {
  cat <<'EOF'
用法：./app.sh [start|stop|restart|status|certificate]
      ./app.sh init --login 账号 --tenant 租户名
      ./app.sh personal [start|stop|restart|status|code|build]
      ./app.sh enterprise --data-dir 目录 命令
      ./app.sh build

默认启动 Linux 企业网页；首次请先用 init 创建系统管理员和首个租户。
SAG_ENTERPRISE_DATA_DIR 设置企业数据目录，默认 .local/super-sag-enterprise。
SAG_ENTERPRISE_LAN_IP 设置本机局域网 IPv4；SAG_ENTERPRISE_PORT 默认 8367。
certificate 显示首次访问需要信任的内网 CA 证书及指纹。
personal 保留原有个人版 Web，SAG_WEB_HOST/PORT 和 SAG_DATA_DIR 保持原有含义。
enterprise 保留原有高级维护入口；build 构建源码，不包含文档组件打包。
EOF
}

require_cli() {
  if [[ ! -x "$CLI" ]]; then
    echo "CLI 尚未构建，请先运行 ./app.sh build，或使用完整企业部署包。" >&2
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
      echo "个人版后台服务正在运行，请先执行 ./app.sh personal stop 再构建。" >&2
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
  echo "查看网页访问码：./app.sh personal code"
}

bundle_environment() {
  if [[ -f "$ROOT_DIR/bundle-info.json" || -e "$ROOT_DIR/enterprise-components/docling" ]]; then
    export SAG_ENTERPRISE_DOCLING_BUNDLE="$ROOT_DIR/enterprise-components/docling"
  fi
}

enterprise_launcher() {
  require_cli
  local python
  if command -v python3 >/dev/null 2>&1; then
    python="$(command -v python3)"
  elif [[ -x "$ROOT_DIR/enterprise-components/docling/python/bin/python3.12" ]]; then
    python="$ROOT_DIR/enterprise-components/docling/python/bin/python3.12"
  else
    echo "缺少 Python 3，请使用完整企业部署包或安装 Python 3。" >&2
    exit 1
  fi
  bundle_environment
  "$python" -B "$ROOT_DIR/scripts/enterprise-launcher.py" "$1" --data-dir "$ENTERPRISE_DATA_DIR" \
    --cli "$CLI" --address "${SAG_ENTERPRISE_LAN_IP:-}" --port "${SAG_ENTERPRISE_PORT:-8367}"
}

command="${1:-start}"
if [[ "$command" == personal ]]; then
  shift
  unset SAG_ENTERPRISE_DATA_DIR SAG_ENTERPRISE_DOCLING_BUNDLE SAG_ENTERPRISE_REQUIRE_DOCLING
  command="${1:-start}"
  mode=personal
else
  mode=enterprise
fi

if [[ "$mode" == enterprise ]]; then
  case "$command" in
    start|stop|restart|status|certificate)
      [[ $# -le 1 ]] || { usage >&2; exit 2; }
      enterprise_launcher "$command"
      exit $?
      ;;
    init)
      shift
      require_cli
      bundle_environment
      if [[ -n "${SAG_ENTERPRISE_DOCLING_BUNDLE:-}" ]]; then
        [[ -f "$SAG_ENTERPRISE_DOCLING_BUNDLE/manifest.json" ]] || {
          echo "企业部署包缺少 Docling 文档组件。" >&2; exit 1;
        }
      elif [[ ! -f "$ENTERPRISE_DATA_DIR/docling/active.json" ]]; then
        echo "未安装 Docling：请使用包含文档组件的企业部署包。" >&2
        exit 1
      fi
      has_system_admin=0
      for argument in "$@"; do
        [[ "$argument" != --system-admin ]] || has_system_admin=1
      done
      if (( has_system_admin )); then
        exec "$CLI" enterprise --data-dir "$ENTERPRISE_DATA_DIR" init "$@"
      else
        exec "$CLI" enterprise --data-dir "$ENTERPRISE_DATA_DIR" init --system-admin "$@"
      fi
      ;;
    enterprise)
      shift
      require_cli
      bundle_environment
      exec "$CLI" enterprise "$@"
      ;;
    build)
      [[ $# -le 1 ]] || { usage >&2; exit 2; }
      if [[ -f "$ENTERPRISE_DATA_DIR/enterprise-instance.json" ]] && enterprise_launcher status >/dev/null 2>&1; then
        echo "企业服务正在运行，请先执行 ./app.sh stop 再构建。" >&2
        exit 1
      fi
      build
      exit $?
      ;;
    -h|--help|help) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
  esac
fi

case "$command" in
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
      echo "后台服务未运行，请先执行 ./app.sh personal start。" >&2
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
