# First whole repair by a worker, 28 December 2026

Apple M4, Qwen3 1.7B, on a copy of our own practice project `fixtures/project` (one planted bug, two source files).

| Worker | Answers needed | Time, model loading and builds included |
|---|---|---|
| untrained | 1 | 39 s |
| trained (run 1) | 1 | 31 s |

Another model test was running at the same time, so the times are only a rough guide. The bug was easy: both workers fixed it, so this shows that the process works, not that training helped.

- The project stayed byte for byte the same until approval.
- Without approval, with a wrong code, and with a code already used: refused.
- After approval all 6 tests passed, including 2 the worker had never been shown.
- After undo the project was identical to the start.

Not shown yet: a project written by someone else, with a real bug and libraries from the internet.
