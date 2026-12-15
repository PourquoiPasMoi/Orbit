#requires -Version 7.4
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Notes,
    [switch]$Publish
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$repo = 'PourquoiPasMoi/Orbit'
$notesText = (Get-Content -LiteralPath $Notes -Raw).Trim()
if (!$notesText) { throw 'Release notes are empty' }
Push-Location "$PSScriptRoot/.."
try {
    $config = Get-Content src-tauri/tauri.conf.json -Raw | ConvertFrom-Json
    $version = $config.version
    $tag = "v$version"
    if ($version -notmatch '^\d+\.\d+\.\d+$' -or
        (Get-Content package.json -Raw | ConvertFrom-Json).version -ne $version -or
        (Get-Content src-tauri/Cargo.toml -Raw) -notmatch ('(?m)^version = "' + [regex]::Escape($version) + '"\s*$')) {
        throw 'Set a consistent stable version across the app and lockfiles'
    }
    if (git status --porcelain) { throw 'Commit changes first' }
    $commit = git rev-parse HEAD
    if ($Publish) {
        if ((gh api user --jq .login) -ne 'PourquoiPasMoi') { throw 'Check the active GitHub account' }
        if ((gh api "repos/$repo/commits/main" --jq .sha) -ne $commit) { throw 'Push this commit to main first' }
        $current = gh release list --repo $repo --exclude-drafts --exclude-pre-releases --limit 1 --json tagName --jq '.[0].tagName // empty'
        if ($current -and [version]($current.TrimStart('v')) -ge [version]$version) { throw 'Increase the version before publishing' }
    }
    npm.cmd ci
    $env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$($PWD.Path)=/orbit" + [char]31 + "--remap-path-prefix=$env:USERPROFILE=/home/build"
    cargo test --release --locked --manifest-path src-tauri/Cargo.toml
    cargo clippy --release --locked --manifest-path src-tauri/Cargo.toml --tests -- -D warnings
    $localKey = !$env:TAURI_SIGNING_PRIVATE_KEY
    try {
        if ($localKey) {
            $dir = Join-Path $env:USERPROFILE '.tauri\Orbit'
            $env:TAURI_SIGNING_PRIVATE_KEY = Get-Content -Raw -LiteralPath "$dir\release.key"
            $secure = (Get-Content -Raw -LiteralPath "$dir\key.dpapi").Trim() | ConvertTo-SecureString
            $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = [Net.NetworkCredential]::new('', $secure).Password
        }
        npm.cmd run installer
    } finally {
        if ($localKey) {
            $env:TAURI_SIGNING_PRIVATE_KEY = $null
            $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = $null
        }
    }
    if (git status --porcelain) { throw 'Tracked files changed during the build' }
    $out = 'src-tauri/target/release/bundle/nsis'
    $filename = "Orbit_$($version)_x64-setup.exe"
    $exe = "$out/$filename"
    node scripts/verify.cjs $exe
    $signature = (Get-Content -Raw -LiteralPath "$exe.sig").Trim()
    $manifest = [ordered]@{
        version = $version
        notes = $notesText
        pub_date = [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ssZ')
        platforms = @{
            'windows-x86_64' = @{
                signature = $signature
                url = "https://github.com/$repo/releases/download/$tag/$filename"
            }
        }
    }
    $manifest | ConvertTo-Json -Depth 5 | Set-Content -Encoding utf8NoBOM "$out/latest.json"
    $hash = (Get-FileHash -Algorithm SHA256 $exe).Hash.ToLowerInvariant()
    "$hash  $filename" | Set-Content -Encoding ascii "$out/SHA256SUMS.txt"
    if ($Publish) {
        gh release create $tag --repo $repo --target $commit --draft --title "Orbit $version" --notes "$notesText" $exe "$exe.sig" "$out/latest.json" "$out/SHA256SUMS.txt"
        gh release edit $tag --repo $repo --draft=false --latest
    }
    Write-Host "Orbit $version · $hash"
} finally {
    Pop-Location
}
