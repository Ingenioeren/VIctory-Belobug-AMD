# VIctory for mid-range AMD cards (`midrange-foxhound`)

This branch is [foxhound](https://github.com/readmet3xt-lab/foxhound) **0.2.0-pre.5** (a VIctory fork) plus changes
that make it run, and run faster, on a **mid-range AMD card**. You need your own copy of the game; nothing from it is
in this repository. All credit for the layer goes to readmet3xt-lab (foxhound), [Marvisak/VIctory](https://github.com/Marvisak/VIctory)
and the forks this work builds on or ports from: Belobug, Coldtrain, trustno1-coder (VIctory-NVIDIA), DexNom,
crossducking (RAZDA4A-XEN), TaynanGT (Vice-Tay), fxceless, avatarmanz, codec-d/cool_fox and others.

**Tested on one PC only:** RX 6750 XT 12 GB (RDNA2), i7-12700KF, 48 GB RAM, Windows 11, Smart Access Memory on.
The changes were found and written with AI assistance (Claude Code and OpenAI Codex) and checked by automated
test runs on that PC: about 65 runs on 27-28 Nov 2026, each in the world with walking and camera turns.

## Results on the RX 6750 XT (Series S profile, diag build, `scripts\play-midrange.ps1`)

Rendered frames a second; "draws" is how many draw calls the title makes a frame, which is what the frame rate
follows.

| Scene | Draws a frame | foxhound as it is | this branch |
|---|---|---|---|
| Prologue (prison, boat) | 1,000-1,600 | GPU lost about 4 s into the world | **23-25 fps** (40-43 ms) |
| Open world, after the prologue | 6,000-7,000 | - | **15-16 fps** (63-66 ms) |
| Played by hand for 50 min | 850-7,200 | - | 23-28 fps in the prologue, 12-15 in the busiest open world; no crash |

With `-AmdFrameGen` (AMD FSR 3 frame generation) the card shows about twice the frames; rendered frames fall by
about 1.5 a second (14 fps rendered in the open world).

**What limits it:** the CPU. In the open world the card works about 4 ms of a 66 ms frame; about 39 ms go to the
submitting thread preparing the frame for the card: copying the title's changed memory to the card (~16 ms,
~44 MB a frame) and waiting for small read-backs (~12 ms). That translation is what this branch works on next.

Earlier on the same PC: our Belobug-based branch was stable at 6-7 fps.

## What this branch adds to foxhound

All switches are off by default; `scripts\play-midrange.ps1` turns on the measured set.

- **RDNA2 stability:** `VICTORY_SPLIT_SUBMIT=N` (one `ExecuteCommandLists` per N runs instead of very large
  submissions; the device was lost without it), `VICTORY_RESIDENCY_LIMITED=1` and `VICTORY_LOW_MEMORY=1` (the
  smaller-PC memory budgets, also on a 48 GB PC).
- **No ghosting:** `VICTORY_OWN_UPSCALER=1` (default here: our own non-temporal upscale of the 720p picture), or with
  frame generation `VICTORY_FSR_RESET=1` (the title's FidelityFX upscaler runs with its history reset every frame;
  without it moving people left trails, "three frames at once").
- **AMD FSR 3 frame generation:** `VICTORY_FSR_FRAMEGEN=1` (ported from trustno1-coder's VIctory-NVIDIA) with a
  HUD-less colour ring `VICTORY_FSR_HUDLESS_RING=1` (from crossducking's RAZDA4A-XEN). Needs AMD's signed DLLs
  `amd_fidelityfx_loader_dx12.dll` and `amd_fidelityfx_framegeneration_dx12.dll` from the
  [AMD FidelityFX SDK](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK) releases; point
  `-FidelityFxDir` at their folder. Get them from AMD only.
- **Memory transfer:** `VICTORY_CARD_NO_REFRESH`, `VICTORY_LAND_CARD`, `VICTORY_COPY_BESIDE`/`STORE_BESIDE`,
  `VICTORY_PLACED_ORDER`/`RETRY`, `VICTORY_WIDE_THREADS` and others: fewer and better-placed copies.
  `VICTORY_PLACED_FILL_REDIRECT` (GPU read-through, from Vice-Tay PR #374) is in, still being measured on AMD.
- **Performance overlay** (diag builds): `VICTORY_PANEL=1`, on by default here; **F3** hides it.
- `RESULTS.md`: one row per tested change, with fps, frame time and draws.

## How to run it

Build the diagnostics build as in foxhound's README below
(`cargo build --locked --profile diag -p victory --features diagnostics`), close other heavy programs, then:

```
scripts\play-midrange.ps1 -Exe <path of your own copy's executable>
scripts\play-midrange.ps1 -Exe <...> -AmdFrameGen -FidelityFxDir <folder with AMD's two DLLs>
```

The first start translates the title's shaders (minutes) and stutters while pipelines are made. In AMD Adrenalin,
leave AMD Fluid Motion Frames off when you use `-AmdFrameGen` (two frame generators fight each other).

## Test reports

If you try it on another card, a short report is welcome as an issue (there is a template): card, RAM, driver,
settings, how long it stayed in the world, the fps and the draws from the overlay. No screenshots, videos or game
files, please.
