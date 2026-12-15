# Antigravity `run_workflow` Templates

Reusable Python workflow scripts for Antigravity's `run_workflow` tool, replacing
manual multi-subagent spawning and timer polling loops for deterministic
fan-out stages.

## `prework-fanout.py`

Fans out read-only release prework audits according to the selected Ceremony
Profile (`Light`, `Standard`, or `Full` from
`dev/plans/prompts/RELEASE-AND-SLICE-PLANNING-TEMPLATE.md`) and aggregates all
structured proposals into `<plan_dir>/prework/slice-9-triage.md` ready for HITL
Gate 1.

- **`Light`:** 3 parallel `flash` audits (`deps`, `cruft`, `docs`).
- **`Standard`:** 4 parallel audits (`Slice 1` deps, `Slice 4` architecture,
  `Slice 5` testing adequacy, `Slice 7` CI/release friction).
- **`Full`:** Slices `1, 2, 3, 5, 6, 7` in parallel, then `Slice 4`
  architecture alignment synthesizing Slices `1–3`.

### Invocation Example (from Antigravity)

```json
{
  "ScriptPath": "/mnt/data/worktrees/fathomdb-0.8.38/dev/plans/workflows/prework-fanout.py",
  "Description": "Run 0.8.38 Standard prework fan-out",
  "Args": {
    "release": "0.8.38",
    "profile": "Standard",
    "plan_dir": "dev/plans/0.8.38",
    "scope_hint": "Focus on single-writer replication and WAL checkpointer seam."
  }
}
```
