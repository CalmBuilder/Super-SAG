"""Extra section 9 samples. Generate once, then reuse the exact stopped instance."""
import hashlib
import io
import json
import time
import urllib.parse
import urllib.request
from uuid import uuid4


def documents(label):
    import fitz
    from docx import Document
    from openpyxl import Workbook
    from PIL import Image, ImageDraw
    from pptx import Presentation

    def saved(obj):
        stream = io.BytesIO()
        obj.save(stream)
        return stream.getvalue()

    for kind in ("md", "py", "pdf", "png", "scan.pdf", "docx", "xlsx", "pptx"):
        marker = f"Corpus{label}{kind.replace('.', '').upper()}ZX"
        if kind == "md":
            data = f"# {marker}\n".encode()
        elif kind == "py":
            data = f'example = "{marker}"\n'.encode()
        elif kind in ("png", "scan.pdf"):
            image = Image.new("RGB", (720, 270), "white")
            ImageDraw.Draw(image).text((25, 60), marker, fill="black",font_size=32)
            stream = io.BytesIO()
            image.save(stream, "PNG" if kind == "png" else "PDF")
            data = stream.getvalue()
        elif kind == "pdf":
            with fitz.open() as doc:
                doc.new_page().insert_text((60, 84), marker)
                data = doc.tobytes()
        elif kind == "docx":
            doc = Document()
            doc.add_paragraph(marker)
            data = saved(doc)
        elif kind == "xlsx":
            book = Workbook()
            sheet = book.active
            sheet.append(["marker", "count"])
            for n in range(26):
                sheet.append([marker, n + 1])
                sheet.row_dimensions[n + 2].hidden = n >= 12
            data = saved(book)
        else:
            slides = Presentation()
            slide = slides.slides.add_slide(slides.slide_layouts[0])
            slide.shapes.title.text = marker
            data = saved(slides)
        yield f"{label}-example.{kind}", marker, data


def add_samples(owner, folder, label, first):
    rows = []
    for name, marker, data in documents(label):
        target = dict(folder_id=folder, name=name, operation_id=str(uuid4()))
        item = owner.call("upload?" + urllib.parse.urlencode({"target": json.dumps(target)}), data)
        rows.append(dict(id=item["id"], revision=item["revision"], name=name, term=marker,
                         folder_id=folder, sha256=hashlib.sha256(data).hexdigest()))
    deadline = time.monotonic()+180
    while owner.call("workspace")["status"]["tasks"]:
        if time.monotonic() > deadline:
            raise TimeoutError("indexing section 9 samples")
        time.sleep(.5)
    headers = {"Origin":owner.origin, "X-Sag-Tenant":owner.state["tenant_id"],
               "X-Sag-Scope":str(owner.state["scope_version"]), "Content-Type":"application/json"}
    body = json.dumps(dict(question="请引用原文核对 "+first["term"],conversation_id=None)).encode()
    with owner.opener.open(urllib.request.Request(owner.origin+"/enterprise/ask",data=body,headers=headers),timeout=60) as response:
        frames = [json.loads(row) for row in response if row.strip()]
    if not any(row["type"] == "complete" for row in frames):
        raise RuntimeError("sample note answer failed")
    answer = next(row["value"] for row in frames if row["type"]=="complete")
    assert answer["turn"]["citations"][0]["sha256"]==first["sha256"]
    note = owner.call("note/save",dict(conversation_id=answer["conversation_id"],message_index=0,
                                       folder_id=folder,file_name="引用核对.md",operation_id=str(uuid4())))
    file_id=note["summary"]["path"]
    with owner.opener.open(urllib.request.Request(owner.origin+"/enterprise/file/download?"+urllib.parse.urlencode({"file_id":file_id}),headers=headers),timeout=30) as response:
        content=response.read()
    rows.append(dict(id=file_id,revision=1,name="引用核对.md",folder_id=folder,source=first["id"],
                     sha256=hashlib.sha256(content).hexdigest()))
    deadline = time.monotonic() + 180
    while True:
        state = owner.call("workspace")["status"]
        if not state["tasks"]:
            break
        if time.monotonic() > deadline:
            raise TimeoutError("indexing note")
        time.sleep(.5)
    indexed = {item["id"]: item for item in owner.call("files?" + urllib.parse.urlencode({"folder_id": folder}))}
    for row in rows:
        item = indexed[row["id"]]
        row.update(indexed=item["indexed"], converted=item.get("converted"), revision=item["revision"])
    return rows
