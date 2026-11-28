# SPDX-License-Identifier: AGPL-3.0-only
# One command: connects your editors and coding agents to Tandem. Pass --dry-run to preview, --help for options.
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
foreach ($python in 'py', 'python', 'python3') {
    if (Get-Command $python -ErrorAction SilentlyContinue) {
        & $python -c 'import sys; raise SystemExit(sys.version_info < (3, 10))'
        if ($LASTEXITCODE -eq 0) {
            & $python "$here\poc\tandem.py" setup @args
            exit $LASTEXITCODE
        }
    }
}
Write-Error 'Tandem needs Python 3.10 or later.'
exit 1
