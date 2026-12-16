"""Observe the serialized DOCX with the standard library's ZIP and XML readers."""
import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
from xml.etree import ElementTree
from zipfile import ZipFile

word = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
binary, fixture = sys.argv[1:]
with TemporaryDirectory() as temp:
    output = Path(temp) / "saved.docx"
    subprocess.run([binary, "resave", fixture, output], check=True)
    result = {}
    with ZipFile(output) as archive:
        for kind in ("footnote", "endnote"):
            root = ElementTree.fromstring(archive.read(f"word/{kind}s.xml"))
            result[kind] = {
                note.attrib[word + "id"]: [
                    note.get(word + "type"),
                    "".join(text.text or "" for text in note.iter(word + "t")),
                ]
                for note in root.findall(word + kind)
            }
    print(json.dumps(result))
