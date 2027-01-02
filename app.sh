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
用法：./app.sh [start|stop|restart|status|certificate|diagnose]
      ./app.sh systemd-name|systemd-unit
      ./app.sh backup --output <archive.tar>
      ./app.sh verify-backup <archive.tar> --sha256 <hash>
      ./app.sh restore --archive <archive.tar> --sha256 <hash>
      ./app.sh restore-review --operation <id> (--list | --decisions <file>)
      ./app.sh restore-release --operation <id> --review-sha256 <hash>
      ./app.sh maintenance-resume --operation <id>
      ./app.sh migrate
      ./app.sh recover-admin --login <login> --ticket <id>
      ./app.sh maintenance-adopt --tenant-id 首个租户ID
      ./app.sh init --login 账号 --tenant 租户名
      ./app.sh personal [start|stop|restart|status|code|build]
      ./app.sh enterprise --data-dir 目录 命令
      ./app.sh build

默认启动 Linux 企业网页；首次请先用 init 创建系统管理员和首个租户。
SAG_ENTERPRISE_DATA_DIR 设置企业数据目录，默认 .local/super-sag-enterprise。
SAG_ENTERPRISE_LAN_IP 设置本机局域网 IPv4；SAG_ENTERPRISE_PORT 默认 8367。
SAG_ENTERPRISE_DOCLING_BUNDLE 指向源码部署的完整文档组件目录，发布包固定使用随包组件。
SAG_ENTERPRISE_TLS_CONNECTION_LIMIT 设置直连 HTTPS 连接上限，默认 1024，修改后 restart。
diagnose 检查运行健康。diagnose --phase-only 只查维护阶段和操作 ID。
certificate 显示首次访问需要信任的内网 CA 证书及指纹。
personal 保留原有个人版 Web，SAG_WEB_HOST/PORT 和 SAG_DATA_DIR 保持原有含义。
enterprise 保留原有高级维护入口；build 构建源码，不包含文档组件打包。
EOF
}

require_cli() {
  if [[ ! -x "$CLI" ]]; then
    if [[ "$mode" == personal ]]; then
      echo "个人版 CLI 尚未构建，请先运行 ./app.sh personal build。" >&2
    elif [[ -f "$ROOT_DIR/bundle-info.json" ]]; then
      echo "企业部署包缺少可执行 CLI。请校验 SHA256SUMS 并重新解压同一架构的完整部署包，保留原数据目录。" >&2
    else
      echo "企业源码缺少 CLI。请在 feature/enterprise-tenants 分支执行 npm ci 和 ./app.sh build，再准备 Docling 组件。" >&2
    fi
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
  if [[ -f "$ROOT_DIR/bundle-info.json" ]]; then
    export SAG_ENTERPRISE_DOCLING_BUNDLE="$ROOT_DIR/enterprise-components/docling"
  elif [[ -n "${SAG_ENTERPRISE_DOCLING_BUNDLE:-}" ]]; then
    if [[ "$SAG_ENTERPRISE_DOCLING_BUNDLE" != /* ]]; then
      export SAG_ENTERPRISE_DOCLING_BUNDLE="$CALLER_DIR/$SAG_ENTERPRISE_DOCLING_BUNDLE"
    fi
  elif [[ -e "$ROOT_DIR/enterprise-components/docling" ]]; then
    export SAG_ENTERPRISE_DOCLING_BUNDLE="$ROOT_DIR/enterprise-components/docling"
  else
    unset SAG_ENTERPRISE_DOCLING_BUNDLE
  fi
}

enterprise_launcher() {
  if [[ "$1" != diagnose && "$1" != status && "$1" != stop ]]; then require_cli; fi
  local python
  if command -v python3 >/dev/null 2>&1; then
    python="$(command -v python3)"
  elif [[ -x "$ROOT_DIR/enterprise-components/docling/python/bin/python3.12" ]]; then
    python="$ROOT_DIR/enterprise-components/docling/python/bin/python3.12"
  else
    echo "缺少 Python 3，请使用完整企业部署包或安装 Python 3。" >&2
    exit 1
  fi
  if [[ "$1" == backup || "$1" == verify-backup || "$1" == restore-release || "$1" == restore-review || "$1" == restore || "$1" == maintenance-resume ]]; then
    "$python" -I -B "$ROOT_DIR/scripts/enterprise-launcher.py" "$@" --data-dir "$ENTERPRISE_DATA_DIR" --cli "$CLI"
    return
  fi
  if [[ "$1" == diagnose ]]; then
    "$python" -I -B "$ROOT_DIR/scripts/enterprise-launcher.py" "$@" --data-dir "$ENTERPRISE_DATA_DIR"
    return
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
    diagnose)
      [[ $# == 1 || ( $# == 2 && $2 == --phase-only ) ]] || { usage >&2; exit 2; }
      enterprise_launcher "$@"
      exit $?
      ;;
    start|stop|restart|status|certificate|systemd-name|systemd-unit)
      [[ $# -le 1 ]] || { usage >&2; exit 2; }
      enterprise_launcher "$command"
      exit $?
      ;;
    backup|verify-backup|restore|restore-release|restore-review|maintenance-resume)
      case "$command" in
        backup) [[ $# == 3 && $2 == --output ]] || { usage >&2; exit 2; } ;;
        verify-backup) [[ $# == 4 && $3 == --sha256 ]] || { usage >&2; exit 2; } ;;
        restore-release) [[ $# == 5 && $2 == --operation && $4 == --review-sha256 ]] || { usage >&2; exit 2; } ;;
        restore-review) [[ ${2:-} == --operation && ( ( $# == 4 && $4 == --list ) || ( $# == 5 && $4 == --decisions ) ) ]] || { usage >&2; exit 2; } ;;
        restore) [[ $# == 5 && $2 == --archive && $4 == --sha256 ]] || { usage >&2; exit 2; } ;;
        maintenance-resume) [[ $# == 3 && $2 == --operation ]] || { usage >&2; exit 2; } ;;
      esac
      cd "$CALLER_DIR"
      enterprise_launcher "$@"
      exit $?
      ;;
    recover-admin)
      shift
      require_cli
      exec "$CLI" enterprise --data-dir "$ENTERPRISE_DATA_DIR" recover-admin "$@"
      ;;
    migrate)
      [[ $# == 1 ]] || { usage >&2; exit 2; }
      require_cli
      exec "$CLI" enterprise --data-dir "$ENTERPRISE_DATA_DIR" migrate
      ;;
    maintenance-adopt)
      shift
      require_cli
      exec "$CLI" enterprise --data-dir "$ENTERPRISE_DATA_DIR" maintenance-adopt "$@"
      ;;
    init)
      shift
      require_cli
      enterprise_launcher check-init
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
      if [[ -f "$ENTERPRISE_DATA_DIR/enterprise-instance.json" ]]; then
        status=0
        enterprise_launcher status >/dev/null 2>&1 || status=$?
        if (( status != 1 )); then
          echo "企业服务正在运行或未确认停服，请先执行 ./app.sh stop 再构建。" >&2
          exit 1
        fi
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
