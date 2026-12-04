param(
    [string]$TapesDir = ".\tapes",
    [switch]$SkipAudit,
    [switch]$Json
)

$env:CARGO_BUILD_JOBS = "2"

if (-not $SkipAudit) {
    python scripts\audit_qvi_tape.py $TapesDir
    if ($LASTEXITCODE -ne 0) {
        exit $LASTEXITCODE
    }
}

$cargoArgs = @("run", "--release", "--", "scan-qvi-funding", "--tapes", $TapesDir)
if ($Json) {
    $cargoArgs += "--json"
}

& cargo @cargoArgs
if ($LASTEXITCODE -ne 0) {
    exit $LASTEXITCODE
}
