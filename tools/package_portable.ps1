# Build & package portable Win64 release of D2R Trade Scan (Rust + Tauri v2)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

Write-Host "[1/4] Building release binary (D2RTradeScan.exe)..." -ForegroundColor Cyan
cargo build --release -p d2r-app
if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed" }

$outDir = Join-Path $root "dist\D2RTradeScan-Rust-Portable-Win64"
$zipPath = Join-Path $root "dist\D2RTradeScan-Rust-Portable-Win64.zip"
if (Test-Path $outDir) { Remove-Item -Recurse -Force $outDir }
if (Test-Path $zipPath) { Remove-Item -Force $zipPath }
New-Item -ItemType Directory -Force -Path $outDir | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $outDir "models\ppocr") | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $outDir "data") | Out-Null

Write-Host "[2/4] Copying runtime binaries, PP-OCRv5 models, and static data..." -ForegroundColor Cyan
Copy-Item (Join-Path $root "target\release\D2RTradeScan.exe") $outDir
$wv2 = Join-Path $root "target\release\WebView2Loader.dll"
if (-not (Test-Path $wv2)) {
    $wv2Found = Get-ChildItem (Join-Path $root "target\release\build") -Recurse -Filter "WebView2Loader.dll" | Where-Object { $_.FullName -match "\\x64\\" } | Select-Object -First 1
    if ($wv2Found) { $wv2 = $wv2Found.FullName }
}
if (Test-Path $wv2) { Copy-Item $wv2 $outDir }
Copy-Item (Join-Path $root "models\onnxruntime.dll") $outDir

foreach ($f in @("det.onnx", "rec.onnx", "rec_charset.json")) {
    Copy-Item (Join-Path $root "models\ppocr\$f") (Join-Path $outDir "models\ppocr\$f")
}
foreach ($f in @("items.csv", "game_dictionary.json", "roll_templates.json", "tooltip_grammar.json", "tooltips.json")) {
    Copy-Item (Join-Path $root "data\$f") (Join-Path $outDir "data\$f")
}

@"
D2R 시세검색 (Rust + Tauri v2 포터블 에디션)
=============================================
1. D2RTradeScan.exe 를 실행하세요. (설치 불필요 · 한글/공백 경로 지원)
2. 게임 내 아이템 툴팁을 캡처(Win+Shift+S / Print Screen)한 뒤 앱에서 Ctrl+V 로 붙여넣거나
   상단 검색창에 '구탄', '신탄', '신라세', '수수께끼', '슬픔' 등 이름/줄임말을 바로 입력해 검색할 수 있습니다.
3. 설정, 검색 기록, 시세 이력 DB 및 WebView2 캐시는 실행 파일 옆 userdata\ 폴더에 저장됩니다.
4. 검색 화면의 [카오스큐브] / [트레더리] 체크박스로 조회 대상 사이트를 바로 켜고 끌 수 있습니다. (트레더리 이용약관 안내는 설정 창에서 확인 가능)
"@ | Set-Content -Encoding UTF8 (Join-Path $outDir "README.txt")

Write-Host "[3/4] Creating portable ZIP..." -ForegroundColor Cyan
Compress-Archive -Path (Join-Path $outDir "*") -DestinationPath $zipPath -CompressionLevel Optimal

Write-Host "[4/4] Package summary:" -ForegroundColor Green
$folderBytes = (Get-ChildItem $outDir -Recurse -File | Measure-Object -Property Length -Sum).Sum
$zipItem = Get-Item $zipPath
$hash = (Get-FileHash $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
Write-Host ("  Uncompressed folder : {0:N2} MB" -f ($folderBytes / 1MB))
Write-Host ("  Portable ZIP        : {0:N2} MB ({1})" -f ($zipItem.Length / 1MB), $zipPath)
Write-Host ("  SHA-256             : {0}" -f $hash)
Get-ChildItem $outDir -Recurse -File | Select-Object Name, @{N='MB';E={[math]::Round($_.Length/1MB,2)}} | Sort-Object MB -Descending | Format-Table -AutoSize
