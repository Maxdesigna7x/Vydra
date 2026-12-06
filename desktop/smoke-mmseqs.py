"""Exercise the staged MMseqs2 binary and reference on a path containing spaces."""

from itertools import takewhile
import os
from pathlib import Path
import sys
import tempfile
from zipfile import ZipFile

resources = Path(__file__).resolve().parent / "resources"
sys.path.insert(0, str(resources / "vydra_core"))
from m4_mmseqs import M4Classifier  # noqa: E402

os.environ["VYDRA_MMSEQS"] = str(resources / "mmseqs" / "bin" / ("mmseqs.exe" if os.name == "nt" else "mmseqs"))
classifier = M4Classifier()
with ZipFile(classifier.bundle) as archive, archive.open("train.fasta") as fasta:
    next(fasta)
    sequence = b"".join(line.strip() for line in takewhile(lambda line: not line.startswith(b">"), fasta)).decode("ascii")
with tempfile.TemporaryDirectory(prefix="Vydra M4 smoke ") as scratch:
    tempfile.tempdir = scratch
    try:
        hits = classifier.search({0: sequence, 1: "MAA"})
    finally:
        tempfile.tempdir = None
assert set(hits) == {0}, "Expected one hit and one abstention"
assert hits[0]["status"] == "best_hit" and hits[0]["fident"] == 1.0, "Expected an exact match"
assert 0 <= int(hits[0]["class_id"]) < 978, "Expected a valid M4 class"
print("MMseqs2 M4 staged reference search passed.")
