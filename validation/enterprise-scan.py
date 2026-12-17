import sys
from pathlib import Path
from PIL import Image,ImageDraw,ImageFont
import pypdfium2

out=Path(sys.argv[1])
font=ImageFont.truetype('/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc',52)
image=Image.new('RGB',(1500,1050),'white')
draw=ImageDraw.Draw(image)
for row,line in enumerate(('培训安排通知','本次培训时间为2026年6月8日至6月12日。','请参加培训的人员按时出席。')):
    draw.text((90,130+row*150),line,font=font,fill='black')
image.save(out,'PDF',resolution=150)
document=pypdfium2.PdfDocument(out)
assert not document[0].get_textpage().get_text_range().strip()
