#!/usr/bin/env python3
"""Compare real personal-workspace saves with the frozen baseline."""
import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import tempfile

spec = importlib.util.spec_from_file_location('personal_helpers', Path(__file__).with_name('local-jev-e2e.py'))
helpers = importlib.util.module_from_spec(spec)
spec.loader.exec_module(helpers)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--binary', required=True)
    parser.add_argument('--baseline', required=True)
    args = parser.parse_args()
    binaries = [str(Path(args.baseline).resolve()), str(Path(args.binary).resolve())]
    with tempfile.TemporaryDirectory(prefix='sag-personal-encoding-') as directory:
        root = Path(directory)
        outputs = []
        cases = [
            ('utf8.md', 'utf-8', b'', '# Personal\r\n\r\n原文內容\r\n'),
            ('utf16le.md', 'utf-16-le', b'\xff\xfe', '# Personal\r\n\r\n原文內容\r\n'),
            ('utf16be.md', 'utf-16-be', b'\xfe\xff', '# Personal\r\n\r\n原文內容\r\n'),
            ('big5.md', 'big5', b'', '# coding: big5\r\n\r\n原文內容\r\n'),
        ]
        for index, binary in enumerate(binaries):
            run = root / str(index)
            data, docs = run / 'data', run / 'docs'
            docs.mkdir(parents=True)
            env = dict(os.environ, SAG_DATA_DIR=str(data), SAG_DESKTOP_DATA_DIR=str(data),
                       XDG_CONFIG_HOME=str(run/'config'), APPDATA=str(run/'config'))
            for name, encoding, bom, body in cases:
                (docs / name).write_bytes(bom + body.encode(encoding))
            def cli(*cmd, check=True):
                return subprocess.run([binary, *cmd], env=env, capture_output=True, text=True, check=check, timeout=90)
            try:
                cli('add', str(docs), '--types', 'md')
                records = {}
                with helpers.CoreClient(data) as wire:
                    for name, encoding, _bom, body in cases:
                        path = docs / name
                        original = path.read_bytes()
                        document = wire.call('read_document', {'path':str(path)})
                        assert document['body'] == body
                        same = wire.call('save_document', {'path':str(path), 'body':body, 'expected_hash':document['hash']})
                        assert path.read_bytes() == original and same['hash'] == document['hash']
                        edited = body.replace('原文內容', '新的內容')
                        saved = wire.call('save_document', {'path':str(path), 'body':edited, 'expected_hash':document['hash']})
                        actual = path.read_bytes()
                        assert actual.decode(encoding).lstrip('\ufeff') == edited
                        if encoding == 'big5':
                            try:
                                wire.call('save_document', {'path':str(path), 'body':edited+'😀', 'expected_hash':saved['hash']})
                                raise AssertionError('Big5 save must reject unmappable characters')
                            except helpers.CoreError:
                                assert path.read_bytes() == actual
                        records[name] = {'sha256':hashlib.sha256(actual).hexdigest(), 'body':saved['body']}
                outputs.append(records)
            finally:
                cli('service', 'stop', check=False)
        assert outputs[0] == outputs[1], (outputs[0], outputs[1])
        if os.environ.get('SAG_TEST_REPORT'):
            def digest(path):
                with open(path,'rb') as file: return hashlib.file_digest(file,'sha256').hexdigest()
            Path(os.environ['SAG_TEST_REPORT']).write_text(json.dumps({
                'baseline_sha256':digest(binaries[0]),'candidate_sha256':digest(binaries[1]),
                'source':'synthetic personal documents','checks':['UTF-8','UTF-16 LE/BE','Big5',
                'CRLF preservation','no-op save preserves bytes','unmappable characters rejected'],
                'results':outputs[1]},ensure_ascii=False,indent=2)+'\n',encoding='utf-8')
        print('PASS: 个人版 UTF-8、UTF-16、Big5 编码及换行保存与基线一致。')


if __name__ == '__main__':
    main()
