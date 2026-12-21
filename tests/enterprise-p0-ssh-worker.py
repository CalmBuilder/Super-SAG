#!/usr/bin/env python3
"""Forward one F1.1 browser run to a preconfigured, host-key-pinned Windows worker."""
import base64
import json
import os
from pathlib import Path
import subprocess
import sys
import time


def powershell_string(value):
    return "'" + value.replace("'", "''") + "'"


def windows_command(ssh, script):
    encoded = base64.b64encode(script.encode('utf-16-le')).decode('ascii')
    return [*ssh, 'powershell.exe', '-NoProfile', '-NonInteractive', '-EncodedCommand', encoded]


def measure_clock(ssh):
    script = "$ProgressPreference='SilentlyContinue'; [Console]::WriteLine([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds())"
    readings = []
    for _ in range(4):
        before = time.time_ns() / 1_000_000
        try:
            sample = subprocess.run(windows_command(ssh, script), stdin=subprocess.DEVNULL,
                                    capture_output=True, encoding='ascii', errors='replace',
                                    timeout=5, check=True)
            after = time.time_ns() / 1_000_000
            windows_ms = int(sample.stdout.strip())
        except (subprocess.SubprocessError, ValueError):
            continue
        readings.append((after - before, windows_ms - after, windows_ms + 1 - before))
    if not readings:
        return {'error': 'Windows clock not measured'}
    rtt, lower, upper = min(readings)
    return {'probe_round_trip_ms': rtt, 'windows_minus_linux_ms': [lower, upper]}


def main():
    payload = json.load(sys.stdin)
    config = os.environ['SAG_F11_SSH_CONFIG']
    host = os.environ['SAG_F11_SSH_HOST']
    node = powershell_string(os.environ['SAG_F11_WIN_NODE'])
    runner = powershell_string(os.environ['SAG_F11_WIN_WORKER'])
    script = ("$ErrorActionPreference='Stop'; $ProgressPreference='SilentlyContinue'; "
              "$OutputEncoding=[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false); "
              "$packet=[Console]::In.ReadLine(); "
              f"$packet | & {node} {runner}; exit $LASTEXITCODE")
    ssh = ['ssh', '-F', config, host]
    clock_start = measure_clock(ssh)
    packet = json.dumps({'input': payload, 'certificatePem': Path(payload['certificate']).read_text()}) + '\n'
    result = subprocess.run(windows_command(ssh, script),
                            input=packet, text=True, encoding='utf-8', errors='replace', capture_output=True)
    if result.returncode:
        print(f'SSH worker failed with exit {result.returncode}', file=sys.stderr)
        return result.returncode
    data = json.loads(result.stdout)
    data['worker']['clock_start'] = clock_start
    data['worker']['clock_end'] = measure_clock(ssh)
    names = {'browser': payload['report']}
    if common := payload.get('commonLoad'):
        names['mixed'] = common['mixedReport']
        if ingest := common.get('ingest'):
            names['interference'] = ingest['report']
    for name, report in data['reports'].items():
        file = Path(names[name])
        if name == 'browser':
            report.update(worker=data['worker'], measurement='separate browser worker diagnostic')
            if report.get('mixed'):
                report['mixed']['report'] = names['mixed']
        with file.open('x', encoding='utf-8') as stream:
            json.dump(report, stream, ensure_ascii=False, indent=2)
            stream.write('\n')
    if data.get('output'):
        print(data['output'], end='')
    if data.get('has_driver_errors'):
        print('The browser worker emitted diagnostic stderr.', file=sys.stderr)
    return data['status']


if __name__ == '__main__':
    os.umask(0o077)
    sys.exit(main())
