# Starts the title with the settings measured best on a mid-range AMD card (README-midrange.md):
# RX 6750 XT 12 GB (RDNA2), 48 GB RAM, Windows 11, Smart Access Memory on.
# It is foxhound's own launcher with the Series S profile, no DLSS and this branch's switches.
#   scripts\play-midrange.ps1 -Exe <path of your own copy's executable>
#   -AmdFrameGen -FidelityFxDir <folder>   AMD FSR 3 frame generation (needs AMD's signed DLLs, see README-midrange.md)
#   -NoPanel                                no performance overlay (F3 also hides it; diag builds only)
#   -More @{VICTORY_X='1'}                  add or override switches
param(
    [Parameter(Mandatory)][string]$Exe,
    [ValidateSet('diag', 'release')][string]$Build = 'diag',   # the numbers in README-midrange.md are from diag builds; the overlay needs one
    [switch]$AmdFrameGen,
    [string]$FidelityFxDir = '',
    [switch]$NoPanel,
    [hashtable]$More = @{}
)
$switches = @{
    # RDNA2 stability: smaller submissions and the smaller-PC memory budgets (the device was lost without them).
    VICTORY_SPLIT_SUBMIT = '1'; VICTORY_RESIDENCY_LIMITED = '1'; VICTORY_LOW_MEMORY = '1'
    # Memory transfer and threading settings measured on the RX 6750 XT.
    VICTORY_FAULT_UNLOCKED = '1'; VICTORY_PLACED_ORDER = '1'; VICTORY_PLACED_RETRY = '1'
    VICTORY_COPY_BESIDE = '1'; VICTORY_STORE_BESIDE = '1'; VICTORY_WIDE_THREADS = '4'
    VICTORY_LAND_CARD = '+0x1412200'; VICTORY_CARD_NO_REFRESH = '1'; VICTORY_GUARD_REST = '2000'
    VICTORY_HOST_LOAD = '1'; VICTORY_SCRATCH_SPARE_MB = '1024'; VICTORY_TEXTURES_IN_PC = '0'
}
if ($AmdFrameGen) {
    # FSR 3 frame generation; the history reset removes the upscaler's ghosting (trails behind moving things).
    $switches.VICTORY_FSR_FRAMEGEN = '1'; $switches.VICTORY_FSR_RESET = '1'; $switches.VICTORY_FSR_HUDLESS_RING = '1'
    if ($FidelityFxDir) { $switches.VICTORY_FIDELITYFX_DIR = $FidelityFxDir }
} else {
    # Our own non-temporal upscale of the title's 720p picture: no ghosting, the highest rendered fps.
    $switches.VICTORY_OWN_UPSCALER = '1'
}
if (-not $NoPanel) { $switches.VICTORY_PANEL = '1' }
foreach ($k in $More.Keys) { $switches[$k] = $More[$k] }
& (Join-Path $PSScriptRoot 'play-foxhound.ps1') -Exe $Exe -Build $Build -SeriesS -Dlss off -More $switches
