# VK Music for GTA VI (1.0.2.1 · VODKA / Larp / VISE)

[![Build & Release](https://github.com/Yuskay0/VK-Music-GTA-VI/actions/workflows/build-release.yml/badge.svg)](https://github.com/Yuskay0/VK-Music-GTA-VI/actions/workflows/build-release.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-x86__64--pc--windows--msvc-orange.svg)](asi/Cargo.toml)
[![LibertyCity.ru](https://img.shields.io/badge/LibertyCity.ru-GTA%20VI%20Mods-2ea44f.svg)](https://libertycity.ru/files/gta-6/250903-vk-music-radiostancija-vk-muzyki-na.html)

[Русская версия](README.md)

Adds a live **VK Music** radio station to GTA VI's radio wheel, routed directly through the game's 3D audio mixer (car speakers, distance attenuation, on-foot headphones), with live track cover art, ITU-R BS.1770-4 loudness normalization, real-time BPM beat tracking, and built-in VK Music ad blocking.

**[Download Installer (Install-VK-Music.cmd)](https://github.com/Yuskay0/VK-Music-GTA-VI/releases/latest/download/Install-VK-Music.cmd)** · **[Download ZIP](https://github.com/Yuskay0/VK-Music-GTA-VI/releases/latest/download/VK-Radio-win-x64.zip)** · [All Releases](https://github.com/Yuskay0/VK-Music-GTA-VI/releases)

> Also featured on **[LibertyCity.ru](https://libertycity.ru/files/gta-6/250903-vk-music-radiostancija-vk-muzyki-na.html)**. Author on LibertyCity: **[Yuskay0](https://libertycity.ru/user/Yuskay0/)**. Source code and the latest releases are always available here on GitHub.

![VK Music on GTA VI's radio wheel with live cover art and track info](docs/screenshot.png)

---

## Installation & Updating

- **Automatic installer:** Close GTA VI, download **[Install-VK-Music.cmd](https://github.com/Yuskay0/VK-Music-GTA-VI/releases/latest/download/Install-VK-Music.cmd)** and run it. It fetches the latest release from GitHub, verifies SHA-256, keeps your existing `vk_radio.toml`, and includes a `[3] Reset VK login` option.
- **Manual (2 files):** Download `VK-Radio-win-x64.zip` from **[Releases](https://github.com/Yuskay0/VK-Music-GTA-VI/releases)** and copy `vk_radio.asi` + `vk_radio.toml` into `%LOCALAPPDATA%\VODKA\mods\`.
- **Custom station logo:** Place any square `logo.png` next to `vk_radio.asi` and restart the game.
- **Switch VK account / reset sign-in:** Close GTA VI and delete or rename `%LOCALAPPDATA%\VKRadio\Profile\`.

---

## Architecture & Verification

- **Single-plugin embedded player:** `vk_radio.asi` (~1 MiB, Rust) runs a dedicated Win32 tray UI thread hosting Microsoft Edge WebView2 (`WebView2LoaderStatic.lib` is statically linked). Audio is captured solely from WebView2's process tree via WASAPI Process Loopback and mixed into GTA VI's wave player.
- **Update notification banner:** Checks GitHub Releases in the background on startup (`check_updates = true`) and shows an in-window banner with an **Open GitHub** button (read-only check; never downloads or modifies binaries on its own).
- **Reproducible CI builds:** Release binaries are built on GitHub's `windows-latest` runners via [`.github/workflows/build-release.yml`](.github/workflows/build-release.yml) with unit tests, SHA-256 checksums, and **GitHub Artifact Attestations** (Sigstore):
  ```bash
  gh attestation verify vk_radio.asi --owner Yuskay0
  ```
- **Local-only session storage:** VK cookies and session state live strictly in `%LOCALAPPDATA%\VKRadio\Profile\`.

---

## Building from Source

```powershell
git clone https://github.com/Yuskay0/VK-Music-GTA-VI.git
cd VK-Music-GTA-VI/asi
cargo test --lib
cargo build --release --target x86_64-pc-windows-msvc
```

---

## License & Credits

Licensed under the [MIT License](LICENSE). Built upon [`c4k3ss/GTA-VI-Spotify-Radio`](https://github.com/c4k3ss/GTA-VI-Spotify-Radio) and [`imkyku/gta-vi-soundcloud-radio`](https://github.com/imkyku/gta-vi-soundcloud-radio). See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
