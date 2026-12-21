@echo off
chcp 65001 >nul
setlocal EnableExtensions DisableDelayedExpansion
title VK Radio for GTA VI - Установщик
set "VKR_SCRIPT_PATH=%~f0"
set "VKR_SCRIPT_DIR=%~dp0"
set "VKR_ARG1=%~1"
set "VKR_ARG2=%~2"
set "PS_EXE=%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe"
if not exist "%PS_EXE%" set "PS_EXE=powershell.exe"
set "PSModulePath="
"%PS_EXE%" -NoProfile -ExecutionPolicy Bypass -Command "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; $ErrorActionPreference='Stop'; $p=$env:VKR_SCRIPT_PATH; $src=[System.IO.File]::ReadAllText($p,[System.Text.Encoding]::UTF8); $m='#__VKR_PS_'+'START__'; $i=$src.IndexOf($m); if($i -lt 0){throw 'Код установщика не найден.'}; $code=$src.Substring($i+$m.Length); & ([scriptblock]::Create($code))"
set "VKR_EXIT=%ERRORLEVEL%"
if not "%VKR_EXIT%"=="0" (
    echo.
    echo [ОШИБКА] Установщик завершился с кодом %VKR_EXIT%.
    pause
)
exit /b %VKR_EXIT%
#__VKR_PS_START__

# VK Radio для GTA VI — текстовый установщик/обновлятор (без .exe).
# Можно открыть в Блокноте и полностью проверить каждую строку.
# Репозиторий: https://github.com/Yuskay0/VK-Radio-GTA-VI

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
} catch { }

$REPO = 'Yuskay0/VK-Radio-GTA-VI'
$ZIP_NAME = 'VK-Radio-win-x64.zip'
$SCRIPT_DIR = ([System.IO.Path]::GetFullPath($env:VKR_SCRIPT_DIR)).TrimEnd('\')
$PROFILE_ROOT = Join-Path $env:LOCALAPPDATA 'VKRadio'
$PROFILE_DIR = Join-Path $PROFILE_ROOT 'Profile'

function Write-Info($t) { Write-Host "  [..] $t" -ForegroundColor Gray }
function Write-Ok($t)   { Write-Host "  [OK] $t" -ForegroundColor Green }
function Write-Warn($t) { Write-Host "  [!!] $t" -ForegroundColor Yellow }
function Write-Err($t)  { Write-Host "  [XX] $t" -ForegroundColor Red }

function Find-ModsDirs {
    $candidates = @(
        (Join-Path $env:LOCALAPPDATA 'VODKA\mods'),
        (Join-Path $env:LOCALAPPDATA 'Larp\mods')
    )
    $found = @()
    foreach ($c in $candidates) {
        $parent = Split-Path -Parent $c
        if ((Test-Path $c) -or (Test-Path $parent)) {
            $found += $c
        }
    }
    return $found
}

function Resolve-TargetModsDir([string]$hint) {
    if ($hint) {
        $p = $hint.Trim().Trim('"')
        if (Test-Path $p -PathType Leaf) { $p = Split-Path -Parent $p }
        if ((Split-Path -Leaf $p) -ieq 'mods') { return $p }
        if (Test-Path (Join-Path $p 'mods')) { return (Join-Path $p 'mods') }
        if (Test-Path (Join-Path $p 'plugins')) { return (Join-Path $p 'plugins') }
        return $p
    }
    $found = Find-ModsDirs
    if ($found.Count -gt 0) {
        Write-Host ''
        Write-Host '  Найденные папки модов:' -ForegroundColor Cyan
        for ($i = 0; $i -lt $found.Count; $i++) {
            Write-Host "    [$($i+1)] $($found[$i])"
        }
        Write-Host '    [0] Указать свой путь вручную'
        Write-Host ''
        $pick = Read-Host '  Выберите номер (Enter = 1)'
        if ([string]::IsNullOrWhiteSpace($pick)) { $pick = '1' }
        $idx = 0
        if ([int]::TryParse($pick, [ref]$idx) -and $idx -ge 1 -and $idx -le $found.Count) {
            return $found[$idx - 1]
        }
    }
    Write-Host ''
    Write-Host '  Укажите папку mods (например: %LOCALAPPDATA%\VODKA\mods):' -ForegroundColor Cyan
    $manual = Read-Host '  Путь'
    $manual = [Environment]::ExpandEnvironmentVariables($manual.Trim().Trim('"'))
    if ([string]::IsNullOrWhiteSpace($manual)) {
        throw 'Путь не указан.'
    }
    return $manual
}

function Get-PackageSource {
    # 1. Если установщик запущен прямо из распакованного архива рядом с vk_radio.asi
    $localAsi = Join-Path $SCRIPT_DIR 'vk_radio.asi'
    $localToml = Join-Path $SCRIPT_DIR 'vk_radio.toml'
    if (Test-Path $localAsi) {
        Write-Info "Использую локальные файлы из $SCRIPT_DIR"
        return @{ Dir = $SCRIPT_DIR; Temp = $null; Version = 'local' }
    }

    # 2. Иначе скачиваем последний официальный релиз с GitHub Releases
    Write-Info "Запрашиваю последний релиз https://github.com/$REPO/releases/latest ..."
    $headers = @{ 'User-Agent' = 'VK-Radio-Installer'; 'Accept' = 'application/vnd.github+json' }
    $rel = Invoke-RestMethod -Uri "https://api.github.com/repos/$REPO/releases/latest" -Headers $headers
    $zipAsset = $rel.assets | Where-Object { $_.name -eq $ZIP_NAME } | Select-Object -First 1
    if (-not $zipAsset) {
        throw "В релизе $($rel.tag_name) не найден файл $ZIP_NAME."
    }

    $tmp = Join-Path $env:TEMP ("vk_radio_setup_" + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force -Path $tmp | Out-Null
    $zipPath = Join-Path $tmp $ZIP_NAME
    Write-Info "Скачиваю $($rel.tag_name) ($ZIP_NAME)..."
    Invoke-WebRequest -Uri $zipAsset.browser_download_url -OutFile $zipPath -Headers $headers

    # Проверяем SHA-256, если в релизе приложен SHA256SUMS.txt
    $sumAsset = $rel.assets | Where-Object { $_.name -eq 'SHA256SUMS.txt' } | Select-Object -First 1
    if ($sumAsset) {
        $sums = (Invoke-WebRequest -Uri $sumAsset.browser_download_url -Headers $headers).Content
        $expected = $null
        foreach ($line in ($sums -split "`r?`n")) {
            if ($line -match '^([0-9a-fA-F]{64})\s+\*?VK-Radio-win-x64\.zip$') {
                $expected = $Matches[1].ToLowerInvariant()
            }
        }
        if ($expected) {
            $actual = (Get-FileHash -Path $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
            if ($actual -ne $expected) {
                Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
                throw "Не совпал SHA-256 архива! Ожидалось $expected, получено $actual."
            }
            Write-Ok "SHA-256 архива проверен: $($actual.Substring(0, 16))..."
        }
    }

    $extDir = Join-Path $tmp 'pkg'
    Expand-Archive -Path $zipPath -DestinationPath $extDir -Force
    return @{ Dir = $extDir; Temp = $tmp; Version = $rel.tag_name }
}

function Do-Install([string]$hint) {
    $mods = Resolve-TargetModsDir $hint
    New-Item -ItemType Directory -Force -Path $mods | Out-Null

    $pkg = Get-PackageSource
    try {
        $srcAsi = Join-Path $pkg.Dir 'vk_radio.asi'
        $srcToml = Join-Path $pkg.Dir 'vk_radio.toml'
        if (-not (Test-Path $srcAsi)) { throw 'В архиве не найден vk_radio.asi.' }

        Copy-Item -Path $srcAsi -Destination (Join-Path $mods 'vk_radio.asi') -Force
        Write-Ok "Установлен vk_radio.asi -> $mods"

        $dstToml = Join-Path $mods 'vk_radio.toml'
        if (Test-Path $dstToml) {
            Write-Info 'Сохранил существующий vk_radio.toml (ваши настройки и бинды не тронуты).'
        } elseif (Test-Path $srcToml) {
            Copy-Item -Path $srcToml -Destination $dstToml -Force
            Write-Ok "Создан конфиг vk_radio.toml -> $mods"
        }

        # Автоматическая очистка старой версии с VKPlayer.exe
        $oldExe = Join-Path $mods 'VKPlayer.exe'
        if (Test-Path $oldExe) {
            Remove-Item -Path $oldExe -Force
            Write-Ok 'Удалён устаревший VKPlayer.exe (теперь всё встроено в vk_radio.asi).'
        }
        $oldDir = Join-Path $mods 'VKPlayer'
        if (Test-Path $oldDir) {
            Remove-Item -Path $oldDir -Recurse -Force
            Write-Ok 'Удалена устаревшая папка VKPlayer\.'
        }

        Write-Host ''
        Write-Ok "Готово! Установлена версия: $($pkg.Version)"
        Write-Host '  Запускайте GTA VI. При первом запуске откроется окно входа в VK (один раз),' -ForegroundColor White
        Write-Host '  далее плеер живёт в системном трее возле часов.' -ForegroundColor White
    } finally {
        if ($pkg.Temp -and (Test-Path $pkg.Temp)) {
            Remove-Item -Recurse -Force $pkg.Temp -ErrorAction SilentlyContinue
        }
    }
}

function Do-Uninstall([string]$hint) {
    $mods = Resolve-TargetModsDir $hint
    $asi = Join-Path $mods 'vk_radio.asi'
    if (Test-Path $asi) {
        Remove-Item -Path $asi -Force
        Write-Ok "Удалён $asi"
    } else {
        Write-Warn "Файл $asi не найден."
    }
    $ans = Read-Host '  Удалить также настройки vk_radio.toml и кеш громкости? [y/N]'
    if ($ans -match '^[yYдД]') {
        foreach ($f in @('vk_radio.toml', 'vk_radio.log', 'vk_radio_loudness.txt', 'vk_radio_volume.txt', 'vk_radio_state.json')) {
            $fp = Join-Path $mods $f
            if (Test-Path $fp) { Remove-Item -Path $fp -Force }
        }
        Write-Ok 'Конфиг и логи удалены.'
    }
    $ans2 = Read-Host "  Удалить сохранённую сессию VK ($PROFILE_DIR)? [y/N]"
    if ($ans2 -match '^[yYдД]') {
        if (Test-Path $PROFILE_DIR) {
            Remove-Item -Path $PROFILE_DIR -Recurse -Force
            Write-Ok 'Профиль VK удалён.'
        }
    }
}

function Do-ResetLogin {
    Write-Host ''
    Write-Warn 'Перед сбросом закройте GTA VI и убедитесь, что значка VK Radio нет в трее.'
    if (-not (Test-Path $PROFILE_DIR)) {
        Write-Info "Папка профиля не найдена ($PROFILE_DIR) — при следующем запуске сразу откроется окно входа."
        return
    }
    $backup = Join-Path $PROFILE_ROOT ("Profile_backup_" + (Get-Date -Format 'yyyyMMdd_HHmmss'))
    $ans = Read-Host '  Переименовать профиль в резервную копию (чтобы проверить вход с нуля)? [Y/n]'
    if ([string]::IsNullOrWhiteSpace($ans) -or $ans -match '^[yYдД]') {
        Move-Item -Path $PROFILE_DIR -Destination $backup
        Write-Ok "Старый профиль сохранён в: $backup"
        Write-Ok 'При следующем запуске GTA VI откроется чистое окно входа в VK.'
    }
}

# ---- Главный экран ----
Clear-Host
Write-Host '============================================================' -ForegroundColor Cyan
Write-Host '       VK Radio для GTA VI — Установщик (без .exe)' -ForegroundColor White
Write-Host "       https://github.com/$REPO" -ForegroundColor DarkGray
Write-Host '============================================================' -ForegroundColor Cyan
Write-Host ''

# Поддержка drag-and-drop папки на .cmd
if ($env:VKR_ARG1 -and (Test-Path $env:VKR_ARG1)) {
    Do-Install $env:VKR_ARG1
    Write-Host ''
    Read-Host '  Нажмите Enter для выхода' | Out-Null
    exit 0
}

Write-Host '  [1] Установить или обновить VK Radio (настройки сохраняются)'
Write-Host '  [2] Удалить VK Radio'
Write-Host '  [3] Сбросить вход в VK (для смены аккаунта или проверки входа)'
Write-Host '  [0] Выход'
Write-Host ''
$choice = Read-Host '  Выберите действие (Enter = 1)'
if ([string]::IsNullOrWhiteSpace($choice)) { $choice = '1' }

switch ($choice.Trim()) {
    '1' { Do-Install '' }
    '2' { Do-Uninstall '' }
    '3' { Do-ResetLogin }
    '0' { exit 0 }
    default { Write-Warn 'Неизвестный пункт.' }
}

Write-Host ''
Read-Host '  Нажмите Enter для выхода' | Out-Null
