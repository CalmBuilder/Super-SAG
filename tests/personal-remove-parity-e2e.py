#!/usr/bin/env python3
"""Compare personal root and child removal/restoration with the frozen baseline."""
import argparse,hashlib,json,os,subprocess,tempfile
from pathlib import Path


def main():
    parser=argparse.ArgumentParser();parser.add_argument('--binary',required=True);parser.add_argument('--baseline',required=True)
    args=parser.parse_args();binaries=[Path(args.baseline).resolve(),Path(args.binary).resolve()]
    results=[]
    with tempfile.TemporaryDirectory(prefix='sag-personal-remove-parity-') as temporary:
        for index,binary in enumerate(binaries):
            run=Path(temporary)/str(index);docs=run/'docs';child=docs/'child';child.mkdir(parents=True)
            original=child/'synthetic.md';content=b'# Synthetic\nBaselineMarker427\n';original.write_bytes(content)
            env=dict(os.environ,SAG_DATA_DIR=str(run/'data'),SAG_DESKTOP_DATA_DIR=str(run/'data'),XDG_CONFIG_HOME=str(run/'config'))
            def cli(*values):
                result=subprocess.run([str(binary),*map(str,values)],env=env,text=True,capture_output=True,timeout=90)
                assert result.returncode==0,(values,result.stderr)
                return result.stdout
            def hits():return len(json.loads(cli('--fast','BaselineMarker427',docs,'--json'))['results'])
            try:
                cli('add',docs,'--types','md');before=hits();assert before==1
                cli('remove',child);removed=hits();assert removed==0 and original.read_bytes()==content
                cli('add',child);restored=hits();assert restored==1 and original.read_bytes()==content
                cli('remove',docs);empty=len(json.loads(cli('list','--json')));assert empty==0 and original.read_bytes()==content
                cli('add',docs,'--types','md');readded=hits();assert readded==1 and original.read_bytes()==content
                results.append({'initial_hits':before,'child_removed_hits':removed,'child_restored_hits':restored,
                                'root_removed_count':empty,'root_readded_hits':readded,'original_bytes_preserved':True})
            finally:
                subprocess.run([str(binary),'service','stop'],env=env,capture_output=True,timeout=30)
    assert results[0]==results[1]
    if os.environ.get('SAG_TEST_REPORT'):
        hashes=[]
        for binary in binaries:
            with binary.open('rb') as f:hashes.append(hashlib.file_digest(f,'sha256').hexdigest())
        Path(os.environ['SAG_TEST_REPORT']).write_text(json.dumps({'baseline_sha256':hashes[0],
            'candidate_sha256':hashes[1],'source':'synthetic','result':results[1]},ensure_ascii=False,indent=2)+'\n')
    print('PASS: 个人版根目录和子目录的移除、恢复、搜索与原件保留均与基线一致。')

if __name__=='__main__':main()
