@echo off
chcp 65001 >nul
setlocal EnableExtensions DisableDelayedExpansion
title VK Music для GTA VI - Установщик
set "VKM_SCRIPT_PATH=%~f0"
set "VKM_SCRIPT_DIR=%~dp0"
set "VKM_ARG1=%~1"
set "VKM_ARG2=%~2"
set "PS_EXE=%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe"
if not exist "%PS_EXE%" set "PS_EXE=powershell.exe"
set "PSModulePath="
"%PS_EXE%" -NoProfile -ExecutionPolicy Bypass -Command "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; $ErrorActionPreference='Stop'; $p=$env:VKM_SCRIPT_PATH; $src=[System.IO.File]::ReadAllText($p,[System.Text.Encoding]::UTF8); $m='#__VKM_PS_'+'START__'; $i=$src.IndexOf($m); if($i -lt 0){throw 'Код установщика не найден.'}; $code=$src.Substring($i+$m.Length); & ([scriptblock]::Create($code))"
set "VKM_EXIT=%ERRORLEVEL%"
if not "%VKM_EXIT%"=="0" (
    echo.
    echo [ОШИБКА] Установщик завершился с кодом %VKM_EXIT%.
    pause
)
exit /b %VKM_EXIT%
#__VKM_PS_START__

# VK Music для GTA VI — установщик и обновлятор.
# Скачивает актуальный релиз с GitHub и проверяет контрольную сумму SHA-256.
# Репозиторий: https://github.com/Yuskay0/VK-Music-GTA-VI

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
} catch { }

$REPO = 'Yuskay0/VK-Music-GTA-VI'
$ZIP_NAME = 'VK-Radio-win-x64.zip'
$SCRIPT_DIR = ([System.IO.Path]::GetFullPath($env:VKM_SCRIPT_DIR)).TrimEnd('\')
$PROFILE_ROOT = Join-Path $env:LOCALAPPDATA 'VKRadio'
$PROFILE_DIR = Join-Path $PROFILE_ROOT 'Profile'

function Write-Info($t) { Write-Host "  [..] $t" -ForegroundColor Gray }
function Write-Ok($t)   { Write-Host "  [OK] $t" -ForegroundColor Green }
function Write-Warn($t) { Write-Host "  [!!] $t" -ForegroundColor Yellow }
function Write-Err($t)  { Write-Host "  [XX] $t" -ForegroundColor Red }

function Find-ModsDirs {
    $list = New-Object 'System.Collections.Generic.List[string]'
    $candidates = @(
        (Join-Path $env:LOCALAPPDATA 'VODKA\mods'),
        (Join-Path $env:LOCALAPPDATA 'Larp\mods')
    )
    foreach ($c in $candidates) {
        $parent = Split-Path -Parent $c
        if ((Test-Path -LiteralPath $c) -or (Test-Path -LiteralPath $parent)) {
            [void]$list.Add([string]$c)
        }
    }
    return ,([string[]]$list.ToArray())
}

function Resolve-TargetModsDir([string]$hint) {
    if ($hint) {
        $p = [Environment]::ExpandEnvironmentVariables($hint.Trim().Trim('"'))
        if (Test-Path -LiteralPath $p -PathType Leaf) { $p = Split-Path -Parent $p }
        if (-not [System.IO.Path]::IsPathRooted($p)) {
            throw "Указан некорректный путь: $p"
        }
        if ((Split-Path -Leaf $p) -ieq 'mods') { return $p }
        if (Test-Path -LiteralPath (Join-Path $p 'mods')) { return (Join-Path $p 'mods') }
        if (Test-Path -LiteralPath (Join-Path $p 'plugins')) { return (Join-Path $p 'plugins') }
        return $p
    }

    [string[]]$found = @(Find-ModsDirs)
    if ($found.Length -gt 0) {
        Write-Host ''
        Write-Host '  Найденные папки модов:' -ForegroundColor Cyan
        for ($i = 0; $i -lt $found.Length; $i++) {
            Write-Host "    [$($i + 1)] $($found[$i])"
        }
        Write-Host '    [0] Указать свой путь вручную'
        Write-Host ''
        $pick = Read-Host '  Выберите номер (Enter = 1)'
        if ([string]::IsNullOrWhiteSpace($pick)) { $pick = '1' }
        $idx = 0
        if ([int]::TryParse($pick.Trim(), [ref]$idx) -and $idx -ge 1 -and $idx -le $found.Length) {
            return [string]$found[$idx - 1]
        }
    }

    Write-Host ''
    Write-Host '  Укажите полный путь к папке mods (например: %LOCALAPPDATA%\VODKA\mods):' -ForegroundColor Cyan
    $manual = Read-Host '  Путь'
    $manual = [Environment]::ExpandEnvironmentVariables($manual.Trim().Trim('"'))
    if ([string]::IsNullOrWhiteSpace($manual) -or (-not [System.IO.Path]::IsPathRooted($manual))) {
        throw "Некорректный путь: '$manual'. Укажите полный путь (например, C:\... или %LOCALAPPDATA%\VODKA\mods)."
    }
    return $manual
}

function Get-LatestFromGitHub {
    Write-Info "Проверяю последний релиз на GitHub ($REPO)..."
    $headers = @{
        'User-Agent' = 'VK-Music-GTA-VI-Installer'
        'Accept'     = 'application/vnd.github+json'
    }
    $rel = Invoke-RestMethod -Uri "https://api.github.com/repos/$REPO/releases/latest" -Headers $headers
    $zipAsset = $rel.assets | Where-Object { $_.name -eq $ZIP_NAME } | Select-Object -First 1
    if (-not $zipAsset) {
        $zipAsset = $rel.assets | Where-Object { $_.name -like '*.zip' } | Select-Object -First 1
    }
    if (-not $zipAsset) {
        throw "В релизе $($rel.tag_name) не найден ZIP-архив."
    }

    $tmp = Join-Path $env:TEMP ("vk_music_setup_" + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force -Path $tmp | Out-Null
    $zipPath = Join-Path $tmp $zipAsset.name
    Write-Info "Скачиваю $($rel.tag_name) ($($zipAsset.name))..."
    Invoke-WebRequest -Uri $zipAsset.browser_download_url -OutFile $zipPath -Headers $headers

    $sumAsset = $rel.assets | Where-Object { $_.name -eq 'SHA256SUMS.txt' } | Select-Object -First 1
    if ($sumAsset) {
        $sums = (Invoke-WebRequest -Uri $sumAsset.browser_download_url -Headers $headers).Content
        $escapedName = [regex]::Escape($zipAsset.name)
        $expected = $null
        foreach ($line in ($sums -split "`r?`n")) {
            if ($line -match "^([0-9a-fA-F]{64})\s+\*?$escapedName$") {
                $expected = $Matches[1].ToLowerInvariant()
            }
        }
        if ($expected) {
            $actual = (Get-FileHash -Path $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
            if ($actual -ne $expected) {
                Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
                throw "Не совпал SHA-256 архива! Ожидалось $expected, получено $actual."
            }
            Write-Ok "SHA-256 проверен: $($actual.Substring(0, 16))..."
        }
    }

    $extDir = Join-Path $tmp 'pkg'
    Expand-Archive -LiteralPath $zipPath -DestinationPath $extDir -Force
    return @{ Dir = $extDir; Temp = $tmp; Version = [string]$rel.tag_name }
}

function Do-Install([string]$hint, [bool]$useLocal) {
    $mods = Resolve-TargetModsDir $hint
    New-Item -ItemType Directory -Force -Path $mods | Out-Null

    if ($useLocal -and (Test-Path -LiteralPath (Join-Path $SCRIPT_DIR 'vk_radio.asi'))) {
        Write-Info "Режим /local: использую файлы из $SCRIPT_DIR"
        $pkg = @{ Dir = $SCRIPT_DIR; Temp = $null; Version = 'local' }
    } else {
        $pkg = Get-LatestFromGitHub
    }

    try {
        $srcAsi = Join-Path $pkg.Dir 'vk_radio.asi'
        $srcToml = Join-Path $pkg.Dir 'vk_radio.toml'
        if (-not (Test-Path -LiteralPath $srcAsi)) {
            throw 'В скачанном архиве не найден vk_radio.asi.'
        }

        Copy-Item -LiteralPath $srcAsi -Destination (Join-Path $mods 'vk_radio.asi') -Force
        Write-Ok "Установлен vk_radio.asi -> $mods"

        $dstToml = Join-Path $mods 'vk_radio.toml'
        if (Test-Path -LiteralPath $dstToml) {
            Write-Info 'Сохранил существующий vk_radio.toml (ваши настройки и бинды не тронуты).'
        } elseif (Test-Path -LiteralPath $srcToml) {
            Copy-Item -LiteralPath $srcToml -Destination $dstToml -Force
            Write-Ok "Создан конфиг vk_radio.toml -> $mods"
        }

        # Автоматическая очистка старой версии с VKPlayer.exe
        $oldExe = Join-Path $mods 'VKPlayer.exe'
        if (Test-Path -LiteralPath $oldExe) {
            Remove-Item -LiteralPath $oldExe -Force
            Write-Ok 'Удалён устаревший VKPlayer.exe (теперь всё встроено в vk_radio.asi).'
        }
        $oldDir = Join-Path $mods 'VKPlayer'
        if (Test-Path -LiteralPath $oldDir) {
            Remove-Item -LiteralPath $oldDir -Recurse -Force
            Write-Ok 'Удалена устаревшая папка VKPlayer\.'
        }

        Write-Host ''
        Write-Ok "Готово! Установлена актуальная версия: $($pkg.Version)"
        Write-Host '  Запускайте GTA VI. Окно VK Музыки откроется автоматически при старте' -ForegroundColor White
        Write-Host '  (можно свернуть в трей галочкой «Окно при старте»; обновления проверяются в окне).' -ForegroundColor White
    } finally {
        if ($pkg.Temp -and (Test-Path -LiteralPath $pkg.Temp)) {
            Remove-Item -LiteralPath $pkg.Temp -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
}

function Do-Uninstall([string]$hint) {
    $mods = Resolve-TargetModsDir $hint
    $asi = Join-Path $mods 'vk_radio.asi'
    if (Test-Path -LiteralPath $asi) {
        Remove-Item -LiteralPath $asi -Force
        Write-Ok "Удалён $asi"
    } else {
        Write-Warn "Файл $asi не найден."
    }
    $ans = Read-Host '  Удалить также настройки vk_radio.toml и логи? [y/N]'
    if ($ans -match '^[yYдД]') {
        foreach ($f in @('vk_radio.toml', 'vk_radio.log', 'vk_radio_loudness.txt', 'vk_radio_volume.txt', 'vk_radio_state.json')) {
            $fp = Join-Path $mods $f
            if (Test-Path -LiteralPath $fp) { Remove-Item -LiteralPath $fp -Force }
        }
        Write-Ok 'Конфиг и логи удалены.'
    }
    $ans2 = Read-Host "  Удалить сохранённую сессию VK ($PROFILE_DIR)? [y/N]"
    if ($ans2 -match '^[yYдД]') {
        if (Test-Path -LiteralPath $PROFILE_DIR) {
            Remove-Item -LiteralPath $PROFILE_DIR -Recurse -Force
            Write-Ok 'Профиль VK удалён.'
        }
    }
}

function Do-ResetLogin {
    Write-Host ''
    Write-Warn 'Перед сбросом закройте GTA VI и убедитесь, что значка VK Music нет в трее.'
    if (-not (Test-Path -LiteralPath $PROFILE_DIR)) {
        Write-Info "Папка профиля не найдена ($PROFILE_DIR) — при следующем запуске сразу откроется окно входа."
        return
    }
    $backup = Join-Path $PROFILE_ROOT ("Profile_backup_" + (Get-Date -Format 'yyyyMMdd_HHmmss'))
    $ans = Read-Host '  Переименовать профиль в резервную копию (чтобы проверить вход с нуля)? [Y/n]'
    if ([string]::IsNullOrWhiteSpace($ans) -or $ans -match '^[yYдД]') {
        Move-Item -LiteralPath $PROFILE_DIR -Destination $backup
        Write-Ok "Старый профиль сохранён в: $backup"
        Write-Ok 'При следующем запуске GTA VI откроется чистое окно входа в VK.'
    }
}

# ---- Главный экран ----
Clear-Host
Write-Host '============================================================' -ForegroundColor Cyan
Write-Host '             VK Music для GTA VI — Установщик' -ForegroundColor White
Write-Host "       https://github.com/$REPO" -ForegroundColor DarkGray
Write-Host '============================================================' -ForegroundColor Cyan
Write-Host ''

$useLocal = ($env:VKM_ARG1 -ieq '/local') -or ($env:VKM_ARG2 -ieq '/local')
$dragPath = ''
if ($env:VKM_ARG1 -and ($env:VKM_ARG1 -ine '/local') -and (Test-Path -LiteralPath $env:VKM_ARG1)) {
    $dragPath = $env:VKM_ARG1
}

if ($dragPath) {
    Do-Install $dragPath $useLocal
    Write-Host ''
    Read-Host '  Нажмите Enter для выхода' | Out-Null
    exit 0
}

Write-Host '  [1] Установить или обновить VK Music (скачает последнюю версию с GitHub)'
Write-Host '  [2] Удалить VK Music'
Write-Host '  [3] Сбросить вход в VK (для смены аккаунта или проверки входа)'
Write-Host '  [0] Выход'
Write-Host ''
$choice = Read-Host '  Выберите действие (Enter = 1)'
if ([string]::IsNullOrWhiteSpace($choice)) { $choice = '1' }

switch ($choice.Trim()) {
    '1' { Do-Install '' $useLocal }
    '2' { Do-Uninstall '' }
    '3' { Do-ResetLogin }
    '0' { exit 0 }
    default { Write-Warn 'Неизвестный пункт.' }
}

Write-Host ''
Read-Host '  Нажмите Enter для выхода' | Out-Null
