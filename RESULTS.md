# fixloop/foxhound results (RX 6750 XT, Series S profile)

Local only, not pushed. Rendered fps from the `victory_gpu::host` fps lines.
Rows before iteration 57's merge used >=320 s of a 10-minute run; from the
pre.5 merge on, SCORE = 150 s to end of a 5-minute run. Compare like with like.
1% lows: not yet in the log (per-frame times needed; to add).

| iter | commit | change / switch | window | rendered fps (draws/frame from 59 on) | 1% low | ms/frame | preparing ms | copies ms / MB | GPU ms | peak private MB | stable | notes |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 51 | 9aa6c75 | GUARD_REST=1000 | >=320 s | 20.50 | - | 56.8 | 31.8 | - | 2.38 | 24943 | y | rolled back to 2000 |
| 52 | 9aa6c75 | GUARD_REST=2000 | >=320 s | 21.94 | - | 46.2 | 28.1 | - | 3.59 | 24740 | y | |
| 53 | 990320b | VICTORY_HOST_LOAD=1 | >=320 s | 23.77 | - | 42.5 | 25.9 | - | 2.17 | 24866 | y | best set |
| 54 | 5affcce | PROCESS_PRIORITY=above | >=320 s | 23.00 | - | 43.9 | 25.2 | - | 4.65 | 24656 | y | no gain, dropped |
| 55 | 8ac9c23 | UPLOAD_RESIDENT=0 | >=320 s | 23.35 | - | 43.1 | 25.4 | - | 3.22 | ~23622 | n | crash amdxc64 CopyDescriptorsSimple, reverted |
| 56 | bfb55b4 | upload buffer call-site counter | >=320 s | 23.82 | - | 42.4 | 25.8 | 10.54 / 24.7 | 2.27 | 24582 | y | 150 s-end: 21.64 |
| 57 | 6ddc1d3 | SCRATCH_SPARE_MB=1024 | >=320 s | 23.24 | - | 43.2 | 25.2 | 10.36 / 24.6 | 2.63 | ~24.6k | y | 150 s-end: 21.37; no gain, dropped |
| 58 | b8c84a1 | merge foxhound 0.2.0-pre.5 (card-step join, TEXTURES_IN_PC on by default) | 150 s-end, 5 min | 19.81 | - | 51.7 | 27.6 | 11.18 / 26.9 | 5.76 | 25586 | y | new baseline; boat cutscene ran to ~285 s (A holds did not skip it), so the window is mostly cutscene (17-19 fps); play after 300 s 23.6-24.3 fps = pre-merge level; copying back 7.0 ms / 1.19 MB (not lower); list scratch chunks made 240k in 6 min (4x iter 56) |
| 59 | 6cfc7b2 | + SCRATCH_SPARE_MB=1024 on pre.5; FIRST HEAVY-SCENE RUN (open world, Sebastian's live data at ~17:07) | 150 s-end, 5 min | 16.04 (6,438 draws/frame) | - (min report 10.9) | 65.3 | 38.9 | 16.64 / 43.4 | 3.33 | 24521 | y | heavy-scene baseline (not comparable with rows above); scratch chunks: 402 made in total, 482k spare takes (creations solved, fps not measurable vs light scene); copying back 12.1 ms / 1.0 MB; movement stayed inside a house |
| 60 | bd0734d | A/B: pre.5 merge reverted (code = 6ddc1d3), same switches, test save | 150 s-end, 5 min | 15.88 (6,424 draws/frame) | - (min report 12.6) | 63.7 | 37.9 | 15.08 / 42.5 | 3.29 | - | y | same indoor house scene as 59; merged 16.04 vs pre-merge 15.88: no pre.5 regression (gap 0.16 fps, inside noise); copying back 12.4 ms / 1.05 MB (relay thread, beside the submitting one); merge restored in iteration 61 |
| 61 | fbff483 | merged pre.5 restored (revert of bd0734d), same switches, test save | 150 s-end, 5 min | 14.73 (6,769 draws/frame) | - (min report 11.4) | 68.6 | 41.7 | 17.91 / 44.7 | 2.98 | 24507 | y | same house scene, but movement reached the hallway/front door (7.7k draws at 270-300 s); merged 14.73 (61) / 16.04 (59) vs pre-merge 15.88 (60): merged-vs-merged spread 1.3 fps = noise level; textures 2.70 ms on merged (59: 2.59) vs 1.46 pre-merge -> bisect TEXTURES_IN_PC=0 next |
| 62 | d9eac14 | bisect: VICTORY_TEXTURES_IN_PC=0 on merged, test save | 150 s-end, 5 min | 15.42 (6,663 draws/frame) | - (min report 12.8) | 65.5 | 38.7 | 15.74 / 44.5 | 2.90 | 24253 | y | textures 1.89 ms / 26.6 MB (merged with it on: 2.6-2.7, pre-merge 1.46); per 6,400 draws: 16.05 (62) vs 15.58 (61), 16.13 (59), 15.94 (60): all inside the ~1 fps noise, bisect stops, TEXTURES_IN_PC=0 kept (textures -0.8 ms); heap-view pass 16-18 ms a frame waited for at lists' close -> HEAP_VIEW_THREADS next |
| 63 | bf10e0f | VICTORY_HEAP_VIEW_THREADS=8 (views pool 4 -> 8), test save | 150 s-end; actual 6.1 min | 14.55 (7,076 draws/frame) | - (min report 9.8) | 69.67 | 42.08 | 18.33 / 45.32 | 2.22 | 24137 | y | draw-normalised 16.08 vs 16.05 in 62: no throughput gain; heap-view slots 14.04 vs 16.83 ms, close wait 11.31 vs 12.90; textures 3.03 ms / 33.66 MB; copying back 12.00 ms / 0.87 MB; min free RAM 15134 MB; no new crash; 6.1 min exceeds requested 5; move=90 header alone is inconclusive (fl* jobs clamp movement to 150 s) |
| 64 | 5877ab3 | required ten-minute heavy-save memory check; iteration 62 switches | 150 s-end, 10 min | 15.74 (6,054 draws/frame) | - (min report 12.3) | 64.15 | 38.53 | 16.97 / 42.77 | 2.83 | 24329 | y | world 39 s, time limit ~609 s; no new crash; early/late 7-8k-draw samples 13.93/14.20 fps; private RAM approaches plateau 24.3 GB, no sustained fps collapse; driver VRAM/nonlocal peaks unavailable |

Next test: VICTORY_FSR_HUDLESS_RING=1, adapted from RAZDA4A-XEN
453597e; dedicated three-slot RGBA8 Series S colour capture with SDK waits
before reuse/resize, disabled by default. Enable FSR_FRAMEGEN and FSR_RESET,
omit OWN_UPSCALER (the launcher rejects it with FG); retain other switches.
This measures the FG path at the heavy save for the first time, so an on/off
ring follow-up on that same path is needed to isolate its cost. Native fps
remains the score. SDK FG-on present counts do not establish actual generated
frames displayed. Boat-cutscene validation remains outstanding at this save.
