#!/bin/bash
set -euo pipefail
candidate="$1" source_sha="$2" product="$3" arch="$4"
root="$(mktemp -d "${RUNNER_TEMP}/supersag-upgrade-XXXXXXXX")"
evidence="$GITHUB_WORKSPACE/evidence/macos-${arch}-${product}"
output="$GITHUB_WORKSPACE/output/macos-${arch}-${product}"
mkdir -p "$root/data" "$root/installed" "$root/old-mount" "$root/new-mount" "$root/new-src" "$evidence" "$output"
export SAG_DATA_DIR="$root/data" SAG_DESKTOP_DATA_DIR="$root/data" SAG_TEST_SOURCE_ROOT="$GITHUB_WORKSPACE"
printf 1 > "$root/data/cli-initialized"
app="$root/installed/Super-SAG.app"
pid=''
stop_desktop() {
 if [[ -n "$pid" ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; pid=''; fi
 if [[ -x "$app/Contents/Resources/bin/sag" ]]; then "$app/Contents/Resources/bin/sag" service stop >/dev/null 2>&1 || true; fi
}
cleanup() {
 stop_desktop
 hdiutil detach "$root/old-mount" >/dev/null 2>&1 || true
 hdiutil detach "$root/new-mount" >/dev/null 2>&1 || true
 rm -rf -- "$root"
}
trap cleanup EXIT
start_desktop() {
 local label="$1"
 "$app/Contents/MacOS/sag-desktop" >"$evidence/$label.stdout.log" 2>"$evidence/$label.stderr.log" & pid=$!
 local n count
 for n in $(seq 1 120); do
  kill -0 "$pid" 2>/dev/null || { echo "$label desktop exited" >&2; return 1; }
  count=$(osascript -e "tell application \"System Events\" to get count of windows of (first process whose unix id is $pid)" 2>/dev/null || true)
  if [[ "$count" =~ ^[0-9]+$ ]] && ((count > 0)) && [[ -f "$root/data/sag-service.json" ]]; then return 0; fi
  sleep 0.5
 done
 echo "$label desktop window or service did not become ready" >&2; return 1
}
if [[ "$arch" == arm64 ]]; then platform=macos; old_sha=e55b3486e088422dbfe2bee6e4bf4e914dd7a259b42b15dc5ab6d5329368976b
else platform=macos-intel; old_sha=52a416ee68aa1a9aa8f0301da174223c801ce8e6d2a7d87ed81d44ef4a4a198f; fi
export EXPECTED_SHA="$source_sha" EXPECTED_PLATFORM="$platform" CANDIDATE="$candidate"
python3 - <<'PY'
import hashlib,json,os
from pathlib import Path
root=Path(os.environ['CANDIDATE']); meta=json.loads((root/'metadata.json').read_text())
assert meta['commit']==os.environ['EXPECTED_SHA'] and meta['platform']==os.environ['EXPECTED_PLATFORM'] and meta['version']=='0.1.5',meta
files=meta['files']; assert len(files)==1
name,digest=next(iter(files.items())); assert name.endswith('.app.tar.gz')
assert hashlib.sha256((root/name).read_bytes()).hexdigest()==digest
print('Candidate source and archive digest verified')
PY
archive="$candidate/Super-SAG-0.1.5-macOS-${arch}.app.tar.gz"
tar -xzf "$archive" -C "$root/new-src"
newapp="$root/new-src/Super-SAG.app"
test -d "$newapp"
lipo -archs "$newapp/Contents/MacOS/sag-desktop" | grep -qw "$arch"
codesign --verify --deep --strict "$newapp"
newimage="$output/Super-SAG-0.1.5-macOS-${arch}-unsigned-test.dmg"
hdiutil create -volname Super-SAG -srcfolder "$root/new-src" -ov -format UDZO "$newimage" >/dev/null
hdiutil verify "$newimage" >/dev/null
oldname="Super-SAG-0.1.4-macOS-${arch}-unsigned-test.dmg"
gh release download v0.1.4 --repo CalmBuilder/Super-SAG --pattern "$oldname" --dir "$root"
test "$(shasum -a 256 "$root/$oldname" | awk '{print $1}')" = "$old_sha"
hdiutil attach "$root/$oldname" -readonly -nobrowse -mountpoint "$root/old-mount" >/dev/null
ditto "$root/old-mount/Super-SAG.app" "$app"
hdiutil detach "$root/old-mount" >/dev/null
test "$("$app/Contents/Resources/bin/sag" --version)" = 'super-sag 0.1.4'
start_desktop before
python3 "$GITHUB_WORKSPACE/validation/native-upgrade-probe.py" before --cli "$app/Contents/Resources/bin/sag" --root "$root" | tee "$evidence/before.json"
stop_desktop
mv "$app" "$root/previous-Super-SAG.app"
hdiutil attach "$newimage" -readonly -nobrowse -mountpoint "$root/new-mount" >/dev/null
ditto "$root/new-mount/Super-SAG.app" "$app"
hdiutil detach "$root/new-mount" >/dev/null
test "$("$app/Contents/Resources/bin/sag" --version)" = 'super-sag 0.1.5'
start_desktop after
python3 "$GITHUB_WORKSPACE/validation/native-upgrade-probe.py" after --cli "$app/Contents/Resources/bin/sag" --root "$root" | tee "$evidence/after.json"
export PRODUCT="$product" ARCH="$arch" OLD_SHA="$old_sha" NEW_IMAGE="$newimage" EVIDENCE="$evidence"
python3 - <<'PY'
from pathlib import Path
import hashlib,json,os
p=Path(os.environ['NEW_IMAGE'])
result={'product':os.environ['PRODUCT'],'architecture':os.environ['ARCH'],'source_commit':os.environ['EXPECTED_SHA'],'previous_dmg_sha256':os.environ['OLD_SHA'],'candidate_dmg_sha256':hashlib.sha256(p.read_bytes()).hexdigest(),'native_window_visible_before':True,'native_window_visible_after':True,'data_preserved':True,'signing':'ad-hoc; not notarized'}
Path(os.environ['EVIDENCE'],'result.json').write_text(json.dumps(result,indent=2)+'\n')
PY
echo 'PASS macOS native visible desktop and in-place application upgrade'
