"""Local sequence-based classification for the viral eukaryotic branch."""

import csv
import json
import os
import re
import shutil
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory
from zipfile import ZipFile

try:
    from .model_profiles import sha256
except ImportError:
    from model_profiles import sha256


REFERENCE = Path(__file__).resolve().parent / "m4_reference"
ALIGNMENT_FIELDS = ("query", "target", "evalue", "bits", "fident", "nident", "alnlen", "qcov", "tcov")
# Equivalent to the frozen CPU easy-search workflow for protein queries.
# Calling the modules directly also avoids setup of shell utilities on Windows.
SEARCH_COMMANDS = (
    ("createdb", "query.fasta", "query", "--dbtype", "1", "--threads", "4"),
    ("createdb", "train.fasta", "target", "--dbtype", "1", "--threads", "4", "--write-lookup", "0"),
    ("prefilter", "query", "target", "pref", "--max-seqs", "300", "-s", "7.5",
     "-c", "0", "--cov-mode", "0", "--threads", "4"),
    ("align", "query", "target", "pref", "result", "-e", "100000.0", "--alignment-mode", "3",
     "--min-seq-id", "0", "-c", "0", "--cov-mode", "0", "--threads", "4"),
    ("convertalis", "query", "target", "result", "hits.tsv", "--format-mode", "4",
     "--format-output", ",".join(ALIGNMENT_FIELDS), "--threads", "4"),
)


class M4Classifier:
    def __init__(self):
        binary = os.environ.get("VYDRA_MMSEQS") or shutil.which("mmseqs")
        if not binary or not Path(binary).is_file():
            raise FileNotFoundError("MMseqs2 is required for M4. Set VYDRA_MMSEQS to the executable or install it on PATH.")
        self.binary = Path(binary).resolve()
        self.env = os.environ.copy()
        self.env.update(CUDA_VISIBLE_DEVICES="-1", LC_ALL="C")
        self.bundle = REFERENCE / "m4-reference.zip"
        self.metadata = json.loads((REFERENCE / "manifest.json").read_text(encoding="utf-8"))
        if self.metadata["schema"] != 1 or sha256(self.bundle) != self.metadata["archive_sha256"]:
            raise ValueError("M4 reference checksum mismatch.")
        version = self.run("version", timeout=30).strip()
        self.metadata.update(mmseqs_version=version, mmseqs_sha256=sha256(self.binary),
                             search_commands=[list(command) for command in SEARCH_COMMANDS])

    def run(self, *arguments, cwd=None, timeout=None):
        result = subprocess.run([str(self.binary), *arguments], cwd=cwd, env=self.env,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                text=True, encoding="utf-8", errors="replace", timeout=timeout,
                                creationflags=subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0)
        if result.returncode:
            raise RuntimeError(f"MMseqs2 {arguments[0]} failed ({result.returncode}):\n{result.stdout[-4000:]}")
        return result.stdout

    def search(self, sequences):
        """Return the best alignment per input index, omitting queries with no hit."""
        if not sequences:
            return {}
        query_ids = {f"q{index}": index for index in sequences}
        with TemporaryDirectory(prefix="vydra-m4-") as scratch:
            work = Path(scratch)
            with ZipFile(self.bundle) as bundle:
                for name in ("train.fasta", "classes.tsv"):
                    with bundle.open(name) as source, (work / name).open("wb") as target:
                        shutil.copyfileobj(source, target)
            with (work / "classes.tsv").open(encoding="ascii", newline="") as stream:
                classes = dict(csv.reader(stream, delimiter="\t"))
            if len(classes) != self.metadata["rows"]:
                raise ValueError("Wrong number of labels in the M4 reference.")
            with (work / "query.fasta").open("w", encoding="ascii", newline="\n") as stream:
                for query_id, index in query_ids.items():
                    sequence = re.sub(r"[^A-Z]", "X", sequences[index].upper())
                    stream.write(f">{query_id}\n{sequence}\n")
            for command in SEARCH_COMMANDS:
                self.run(*command, cwd=work)
            return read_best_hits(work / "hits.tsv", query_ids, classes)


def read_best_hits(path, query_ids, classes):
    hits = {}
    ranks = {}
    with path.open(encoding="utf-8-sig", newline="") as stream:
        reader = csv.DictReader(stream, delimiter="\t")
        if reader.fieldnames is not None and tuple(reader.fieldnames) != ALIGNMENT_FIELDS:
            raise ValueError(f"Unexpected M4 alignment columns: {reader.fieldnames}")
        for row in reader:
            index = query_ids[row["query"]]
            target = row["target"]
            label = classes[target]
            evalue, bits, identity = (float(row[key]) for key in ("evalue", "bits", "fident"))
            length = int(row["alnlen"])
            rank = (-bits, evalue, -identity, -length, target)
            if index not in ranks or rank < ranks[index]:
                ranks[index] = rank
                hits[index] = dict(status="best_hit", class_id=label, target=target, evalue=evalue,
                                   bits=bits, fident=identity, nident=int(row["nident"]), alnlen=length,
                                   qcov=float(row["qcov"]), tcov=float(row["tcov"]))
    return hits
