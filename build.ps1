# SaveDeck (Rust) build with Docker Desktop.
#   .\build.ps1 test    -> run tests
#   .\build.ps1 build   -> dist\SaveDeck.exe, dist\SaveDeck-x86_64.AppImage, dist\savedeck-linux-x86_64
#   .\build.ps1         -> test + build
param([string]$Mode = "all")
Set-Location $PSScriptRoot
docker image inspect savedeck-rust *> $null
if ($LASTEXITCODE -ne 0) { docker build -t savedeck-rust -f docker/Dockerfile docker; if ($LASTEXITCODE -ne 0) { exit 1 } }
docker run --rm `
    -v "${PWD}:/work" `
    -v savedeck-cargo:/usr/local/cargo/registry `
    -v savedeck-target:/work/target `
    savedeck-rust sh docker/build.sh $Mode
exit $LASTEXITCODE
