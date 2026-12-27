"""Run a WebKit integration test in a throwaway desktop profile."""

import os

from run import trial

os.environ["LAB_E2E"] = "1"
result = trial("native", 1000, 1)
assert result["ok"]
print(
    "Passed: paging, search, report, dialogs, IPC, virtual paths, start, log, cancel, resume, progress, theme"
)
