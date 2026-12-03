# Agent guide — VIctory xmem (NVIDIA)

This file is the durable handoff and working guide for future agent sessions. Read it before investigating or changing the repository. Keep it current whenever the project state, measurements, decisions, or next steps materially change.

## Repository and scope

- Repository: `lukibubi123-create/xmem-Nvidia`
- Default branch: `main`
- Current focus: Group 1.1 — Vulkan command submission / barrier overhead on the NVIDIA path.
- Primary implementation area: `nvidia/um-layer/`
- NVIDIA-specific project notes and measurements: `nvidia/README.md`

## Working rules

1. **Verify before asserting.** Inspect the current branch and source before describing implementation details. Distinguish measured facts, source observations, hypotheses, and proposed experiments.
2. **Preserve behavior during diagnosis.** For Group 1.1, begin with instrumentation only. Do not change synchronization, queue behavior, command ordering, rendering, or memory-management semantics as part of the initial measurement work.
3. **No unrequested writes.** Do not commit, push, merge, or modify project files unless the user explicitly asks. The user has explicitly requested this handoff file; that permission does not authorize unrelated code changes.
4. **Small, reviewable changes.** Explain the purpose and expected overhead of instrumentation. Keep it configurable and disabled by default where practical.
5. **Validate honestly.** Report exactly which builds/tests were run and their outcomes. Never claim a build, test, benchmark, or repository change succeeded unless the tool output confirms it.
6. **Keep this file current.** Update the status, decisions, measurements, and next actions after meaningful progress. Do not overwrite useful history; move completed work into the log below.
7. **Use project documentation as project-specific source.** Check `nvidia/README.md` and relevant source before relying on this summary; documentation may have changed.

## Baseline context (from `nvidia/README.md`)

The README's street-route observations describe:

- Approximately **13,600 small GPU commands** and **1,500 barriers** per frame.
- Approximately **740 passes** and **35–40 ms/frame** of GPU work in the described indoor/open-world measurement.
- The card was reported at about **99% busy**, roughly **115 W of 200 W**, and about **6% memory bandwidth** in the street-route observation.
- A separate residency measurement reports about **2.2 GB/s PCIe reads** and concludes that title-memory placement is not what holds the frame in that test; command/barrier overhead, wave emulation, and ray tracing are identified as likely contributors.
- Ray tracing is reported at about **13 ms/frame** in that observation.

These figures are contextual measurements, not guaranteed current results. Preserve the route, scene, driver, build, and settings when comparing runs. Do not conflate the separate indoor pass-stamp measurement with the street-route residency measurement.

## Group 1.1 — current plan

**Status: not yet instrumented or measured.**

First inspect the actual NVIDIA Vulkan layer implementation and identify how it wraps device/queue function pointers. Then design a low-impact, instrumentation-only change to measure:

- Application-facing `vkQueueSubmit` and `vkQueueSubmit2` call counts.
- Actual downstream/driver submit calls separately, so layer-generated submissions are not mistaken for application submissions.
- Command-buffer counts per submit.
- Wait and signal semaphore counts per submit.
- CPU wall-clock duration spent in the submit wrapper, with aggregate count/total/max and preferably a histogram or buckets if the implementation can do so cheaply.
- Any layer-internal submissions and their reason, counted separately where identifiable.

Prefer periodic aggregate reporting over per-submit logging. Make logging configurable and disabled by default. If a trustworthy frame boundary already exists in the layer, consider per-frame aggregation; otherwise report interval totals/rates and explicitly state that they are not frame-aligned.

### Measurement cautions

- A wrapper's elapsed CPU time is not GPU execution time and does not by itself measure time the GPU spends waiting.
- Count application submissions separately from layer-internal submissions.
- Avoid adding a queue/device idle, fences, timestamp queries, or other synchronization solely for diagnostics.
- Avoid hot-path allocation, formatting, or per-call I/O.
- Account for thread safety: queue submits may originate from multiple threads.
- Check whether both legacy and submit2 entry points are exposed through the layer's dispatch tables and whether aliases/extensions need handling.
- Keep counters' scope clear (per device, per queue, or process-wide); do not aggregate incompatible scopes silently.

## Next actions

1. Inspect `nvidia/um-layer/` and locate the device/queue dispatch setup and wrappers for `vkQueueSubmit` / `vkQueueSubmit2`.
2. Trace how the layer forwards calls to the next layer/driver and identify any submissions generated internally by the layer.
3. Check existing logging, environment-variable conventions, synchronization primitives, and teardown/reporting paths.
4. Propose the smallest instrumentation design before editing code.
5. After user approval for code changes, implement the counters/timing, build the layer, run the existing layer test, and benchmark the same reproducible route/settings.
6. Compare baseline and instrumented runs to quantify instrumentation overhead before trusting the measurements.

## Decision log

- Initial scope is measurement-only; no synchronization or rendering optimizations yet.
- Application submissions and layer-generated submissions must be reported separately.
- No frame attribution should be claimed unless a reliable frame boundary is found and verified.

## Progress log

### 2026-12-03 — handoff initialized

- Confirmed the repository is `lukibubi123-create/xmem-Nvidia`, default branch `main`.
- Read the root `README.md` and `nvidia/README.md`.
- Confirmed `nvidia/um-layer/` is the NVIDIA Vulkan-layer implementation area.
- Group 1.1 source inspection, instrumentation, build, tests, and measurements are still pending.
