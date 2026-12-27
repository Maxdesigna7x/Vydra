"""Exercise file formats with split records and inert markup in the desktop viewer."""

import tempfile
from pathlib import Path

from reports import create, measure

with tempfile.TemporaryDirectory() as root:
    fixture = Path(root) / "sample.html"
    create(fixture, 5000)
    data = fixture.read_bytes().split(b'">[')[1].split(b"]</script>")[0]
    # Include non-ASCII values and an object exceeding the 512 KiB read block.
    data = data.replace(b"Example plain text.", ("á汉字" + "z" * 530000).encode(), 1)
    for extension, content in [
        ("json", b"\xef\xbb\xbf[" + data + b"]"),
        ("jsonl", data.replace(b"}},{", b"}}\r\n{")),
        (
            "html",
            b"""<html><script>throw Error('not executable')</script><script id='data' type='application/json'>["""
            + data
            + b"]</script></html>",
        ),
    ]:
        path = Path(root) / ("table." + extension)
        path.write_bytes(content)
        result = measure(path, 5000, "windowed")
        assert result["rows_dom"] < 80
        print("PASS", extension, result["n"])
