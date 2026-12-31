# Downloads the official TinyASR model files used by TinyVoice into ..\models
$ErrorActionPreference = 'Stop'
$models = Join-Path (Split-Path $PSScriptRoot -Parent) 'models'
New-Item -ItemType Directory -Force -Path $models | Out-Null
$base = 'https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models'
foreach ($name in @('fa.tzf.gz', 'silero_vad.onnx.gz')) {
    $gz = Join-Path $models $name
    $out = Join-Path $models ($name -replace '\.gz$', '')
    if (Test-Path $out) { Write-Host "$out already exists"; continue }
    Write-Host "Downloading $name ..."
    Invoke-WebRequest "$base/$name" -OutFile $gz
    tar -xzf $gz -C $models
    Remove-Item $gz
    Write-Host "Unpacked $out"
}
Write-Host 'Models are ready in' $models
