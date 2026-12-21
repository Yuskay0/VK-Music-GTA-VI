# VK Radio for GTA VI (1.0.2.1 · VODKA / Larp / VISE)

[![Build & Release](https://github.com/Yuskay0/VK-Radio-GTA-VI/actions/workflows/build-release.yml/badge.svg)](https://github.com/Yuskay0/VK-Radio-GTA-VI/actions/workflows/build-release.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-x86__64--pc--windows--msvc-orange.svg)](asi/Cargo.toml)
[![No EXE](https://img.shields.io/badge/Format-Single%20ASI%20(~1%20MB)-brightgreen.svg)](#architecture--security)

[Русская версия](README.md)

Adds a live **VK Music** radio station to GTA VI's radio wheel, routed directly through the game's 3D audio mixer (car speakers, distance attenuation, on-foot headphones), with live track cover art, ITU-R BS.1770-4 loudness normalization, real-time BPM beat tracking, and built-in VK Music ad blocking.

Written in **100% open-source Rust** as a **single standalone `vk_radio.asi`** (~1 MiB) with **no separate `.exe`** and no external DLLs.

**[Download Installer (.cmd)](https://github.com/Yuskay0/VK-Radio-GTA-VI/releases/latest/download/Install-VK-Radio.cmd)** · **[Download ZIP](https://github.com/Yuskay0/VK-Radio-GTA-VI/releases/latest/download/VK-Radio-win-x64.zip)** · [All Releases](https://github.com/Yuskay0/VK-Radio-GTA-VI/releases)

![VK Music on GTA VI's radio wheel with live cover art and track info](docs/screenshot.png)

---

## Installation & Updating

- **Easy (text `.cmd` installer, no `.exe`):** Close GTA VI, download **[Install-VK-Radio.cmd](https://github.com/Yuskay0/VK-Radio-GTA-VI/releases/latest/download/Install-VK-Radio.cmd)** and run it (verifies SHA-256, keeps your existing `vk_radio.toml`, removes legacy `VKPlayer.exe`, and includes a `[3] Reset VK login` option).
- **Manual (2 files):** Download `VK-Radio-win-x64.zip` from **[Releases](https://github.com/Yuskay0/VK-Radio-GTA-VI/releases)** and copy `vk_radio.asi` + `vk_radio.toml` into `%LOCALAPPDATA%\VODKA\mods\`. Delete any old `VKPlayer.exe` or `VKPlayer/` folder.
- **Custom station logo:** Place any square `logo.png` next to `vk_radio.asi` and restart the game.
- **Switch VK account / reset sign-in:** Close GTA VI and delete or rename `%LOCALAPPDATA%\VKRadio\Profile\`.

---

## Architecture & Security

- **No standalone `.exe`:** `vk_radio.asi` runs an isolated Win32 STA UI thread hosting Microsoft Edge WebView2 (`WebView2LoaderStatic.lib` is statically linked). Because `msedgewebview2.exe` runs out-of-process, WASAPI Process Loopback captures only VK Music audio without game sounds.
- **Reproducible CI builds:** Release binaries are built directly from this repository on GitHub's `windows-latest` runners via [`.github/workflows/build-release.yml`](.github/workflows/build-release.yml) with unit tests, SHA-256 checksums, and **GitHub Artifact Attestations** (Sigstore):
  ```bash
  gh attestation verify vk_radio.asi --owner Yuskay0
  ```
- **Local-only session storage:** VK cookies and session state live strictly in `%LOCALAPPDATA%\VKRadio\Profile\`.

---

## Building from Source

```powershell
git clone https://github.com/Yuskay0/VK-Radio-GTA-VI.git
cd VK-Radio-GTA-VI/asi
cargo test --lib
cargo build --release --target x86_64-pc-windows-msvc
```

---

## License & Credits

Licensed under the [MIT License](LICENSE). Built upon [`c4k3ss/GTA-VI-Spotify-Radio`](https://github.com/c4k3ss/GTA-VI-Spotify-Radio) and [`imkyku/gta-vi-soundcloud-radio`](https://github.com/imkyku/gta-vi-soundcloud-radio). See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
