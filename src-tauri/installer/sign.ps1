# Signs one file with Azure Artifact Signing (#558).
#
# Tauri calls this for the app, the uninstaller and each installer
# (`signCommand` in tauri.signing.conf.json), and makes its own updater
# signatures afterwards, so those cover the signed files.
#
# Only works in GitHub Actions, after .github/actions/windows-signing and in a
# job with `id-token: write`. See docs/WINDOWS_SIGNING.md.
param([Parameter(Mandatory)][string]$File)

$ErrorActionPreference = 'Stop'

foreach ($name in 'SIGNING_DIR', 'SIGNTOOL', 'ACTIONS_ID_TOKEN_REQUEST_URL', 'ACTIONS_ID_TOKEN_REQUEST_TOKEN') {
    if (-not [Environment]::GetEnvironmentVariable($name)) { throw "$name is not set, so $File can't be signed." }
}

$sign = @(
    'sign', '/v', '/fd', 'SHA256',
    # The certificates are valid for three days. The timestamp keeps the
    # signature valid after that.
    '/tr', 'http://timestamp.acs.microsoft.com', '/td', 'SHA256',
    # Windows shows this name when it asks whether an .msi may be installed.
    '/d', 'Unkai Mail', '/du', 'https://github.com/firn-labs/unkai-mail',
    '/dlib', (Join-Path $env:SIGNING_DIR 'client\bin\x64\Azure.CodeSigning.Dlib.dll'),
    '/dmdf', (Join-Path $env:SIGNING_DIR 'metadata.json'),
    $File
)

# GitHub's token is only valid for a few minutes, less than the build takes.
# So each file gets a new one instead of one login at the start of the job.
$tokenFile = Join-Path $env:SIGNING_DIR 'github-token'
$env:AZURE_FEDERATED_TOKEN_FILE = $tokenFile
$attempts = 3
try {
    for ($attempt = 1; ; $attempt++) {
        $answer = Invoke-RestMethod "$env:ACTIONS_ID_TOKEN_REQUEST_URL&audience=api://AzureADTokenExchange" `
            -Headers @{ Authorization = "Bearer $env:ACTIONS_ID_TOKEN_REQUEST_TOKEN" } `
            -MaximumRetryCount 3 -RetryIntervalSec 5
        Set-Content $tokenFile $answer.value -NoNewline

        & $env:SIGNTOOL @sign
        if ($LASTEXITCODE -eq 0) { break }
        if ($attempt -eq $attempts) { throw "signtool could not sign $File (exit code $LASTEXITCODE)." }
        # Most often the timestamp server, and a failure here costs the whole build.
        Start-Sleep -Seconds (10 * $attempt)
    }
}
finally {
    Remove-Item $tokenFile -ErrorAction SilentlyContinue
}

& $env:SIGNTOOL verify /pa /tw $File
if ($LASTEXITCODE -ne 0) { throw "Windows doesn't accept the signature of $File." }
