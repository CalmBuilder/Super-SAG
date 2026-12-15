import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys

from PIL import Image, ImageDraw, ImageFont
import pypdfium2

component = Path(sys.argv[1]).resolve()
evidence = Path(sys.argv[2]).resolve()
evidence.mkdir(parents=True, exist_ok=True)
font = next(Path('/usr/share/fonts').rglob('DejaVuSans.ttf'), None)
if font is None:
    font = next(Path('/usr/share/fonts').rglob('LiberationSans-Regular.ttf'))
image = Image.new('RGB', (1500, 1100), 'white')
drawing = ImageDraw.Draw(image)
for row, phrase in enumerate(['Invoice reference Cedar Valley', 'Payment total 742 dollars', 'Document date December fifteen']):
    drawing.text((100, 130 + row * 150), phrase, font=ImageFont.truetype(str(font), 61), fill='black')
scan = evidence / 'scan.pdf'
image.save(scan, format='PDF', resolution=150)
document = pypdfium2.PdfDocument(scan)
page = document[0]
assert not page.get_textpage().get_text_range().strip()
results = []
for root in [Path(argument).resolve() for argument in sys.argv[3:]]:
    sha = subprocess.check_output(['git','-C',root,'rev-parse','HEAD'],text=True).strip()
    for mode, pdf, marker in [
        ('text', root/'core/tests/fixtures/anydoc/pdf-text.pdf', 'Fixture Document'),
        ('ocr', scan, 'Cedar Valley'),
    ]:
        out = evidence / f'{root.name}-{mode}.md'
        env = {**os.environ, 'SAG_CONVERSION_SETTINGS': json.dumps({'do_ocr': mode == 'ocr'})}
        with out.with_suffix('.log').open('w') as log:
            subprocess.run([sys.executable,root/'core/src/docling_runner.py',pdf,'--output-file',out,
                            '--artifacts-path',component/'models','--pdf-backend','pypdfium2'],
                           env=env,stdout=log,stderr=subprocess.STDOUT,check=True,timeout=300)
        text = out.read_text()
        assert marker.casefold() in text.casefold(), (mode,text[:2000])
        if mode == 'ocr':
            assert '742' in text,text
        results.append({'commit':sha,'mode':mode,'source_sha256':hashlib.sha256(pdf.read_bytes()).hexdigest(),
                        'output_sha256':hashlib.sha256(out.read_bytes()).hexdigest(),'marker':marker})
        print(f'PASS {root.name} {mode} {sha}',flush=True)
(evidence/'results.json').write_text(json.dumps(results,indent=2)+'\n')
