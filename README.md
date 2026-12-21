# VK Radio для GTA VI (1.0.2.1 · VODKA / Larp / VISE)

[![Build & Release](https://github.com/Yuskay0/VK-Radio-GTA-VI/actions/workflows/build-release.yml/badge.svg)](https://github.com/Yuskay0/VK-Radio-GTA-VI/actions/workflows/build-release.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-x86__64--pc--windows--msvc-orange.svg)](asi/Cargo.toml)
[![No EXE](https://img.shields.io/badge/Format-Single%20ASI%20(~1%20MB)-brightgreen.svg)](#как-это-работает-без-exe)

[English version](README.en.md)

Добавляет радиостанцию **VK Music** прямо в колесо радио GTA VI: живой 3D-звук через микшер самой игры (динамики авто, затухание при выходе, наушники пешком), живые обложки треков, выравнивание громкости по ITU-R BS.1770-4, передачу BPM для анимаций персонажа и встроенную блокировку рекламы VK Музыки.

Написано полностью на **открытом Rust** в виде **одного файла `vk_radio.asi`** (~1 МБ) без отдельного `.exe` и без сторонних DLL.

**[Скачать установщик (.cmd)](https://github.com/Yuskay0/VK-Radio-GTA-VI/releases/latest/download/Install-VK-Radio.cmd)** · **[Скачать ZIP](https://github.com/Yuskay0/VK-Radio-GTA-VI/releases/latest/download/VK-Radio-win-x64.zip)** · [Все релизы](https://github.com/Yuskay0/VK-Radio-GTA-VI/releases)

![VK Music на колесе радио GTA VI с живой обложкой и названием трека](docs/screenshot.png)

---

## Как это работает без `.exe`

- В папке `mods` лежат всего **2 файла**: `vk_radio.asi` и `vk_radio.toml`.
- При запуске игры сам `vk_radio.asi` в отдельном фоновом UI-потоке поднимает **иконку в системном трее** и встроенное окно **Microsoft Edge WebView2** (загрузчик `WebView2LoaderStatic.lib` слинкован статически, сам Edge WebView2 уже встроен в Windows 10/11).
- В первый запуск окно входа в VK откроется автоматически. Достаточно **один раз** войти в аккаунт (логин/пароль или QR-код), после чего сессия сохраняется в `%LOCALAPPDATA%\VKRadio\Profile\`.
- Во все следующие запуски GTA VI окно остаётся свёрнутым в трей, музыка стартует сама при выборе станции **VK Music**, а в любой момент можно кликнуть по значку в трее, чтобы открыть окно VK Музыки, переключить плейлист или покрутить ползунок громкости.
- Поскольку Edge WebView2 (`msedgewebview2.exe`) всегда работает отдельным процессом Windows, перехват звука через WASAPI Process Loopback захватывает **только** звук VK Музыки, не смешивая его со звуками игры или других программ.

---

## Установка и обновление

### Способ 1: Автоматический установщик (`Install-VK-Radio.cmd`)
1. Закройте GTA VI и скачайте **[Install-VK-Radio.cmd](https://github.com/Yuskay0/VK-Radio-GTA-VI/releases/latest/download/Install-VK-Radio.cmd)** (обычный текстовый скрипт, можно открыть в Блокноте).
2. Запустите его и нажмите **Enter** (`[1] Установить или обновить VK Radio`).
   - Скрипт сам найдёт `%LOCALAPPDATA%\VODKA\mods\` (или другую папку модов), проверит SHA-256 архива, обновит `vk_radio.asi`, **сохранит ваш `vk_radio.toml`** и удалит старый `VKPlayer.exe`.
   - В этом же меню есть пункты `[2] Удалить` и `[3] Сбросить вход в VK` (для смены аккаунта).

### Способ 2: Вручную (всего 2 файла)
1. Скачайте свежий `VK-Radio-win-x64.zip` из раздела **[Releases](https://github.com/Yuskay0/VK-Radio-GTA-VI/releases)**.
2. Скопируйте **2 файла** в папку модов `%LOCALAPPDATA%\VODKA\mods\` (если раньше стояла старая версия с `VKPlayer.exe` или папкой `VKPlayer` — удалите их, сохранённая сессия VK подхватится автоматически):
   - `vk_radio.asi`
   - `vk_radio.toml`
3. Запустите GTA VI через VODKA / Larp / VISE:
   - При первом запуске откроется окно **VK Radio · Вход и настройка** — войдите в свой аккаунт VK (логин/пароль или QR-код) и закройте окно (оно свернётся в трей).
   - Выберите станцию **VK Music** на колесе радио!

> **Свой логотип станции:** положите квадратный файл `logo.png` (256×256) рядом с `vk_radio.asi` и перезапустите игру.
> **Сменить аккаунт VK / сбросить вход:** закройте игру и удалите (или переименуйте) папку `%LOCALAPPDATA%\VKRadio\Profile\`, либо выберите пункт `[3]` в `Install-VK-Radio.cmd`.
> **Требования:** Windows 10 (сборка 20348+) или Windows 11, Microsoft Edge WebView2 Runtime (предустановлен в Windows 10/11).

---

## Управление (все клавиши перебинживаются в `vk_radio.toml`)

| Действие | Клавиатура (по умолчанию) | Геймпад Xbox | Геймпад DualSense / DS4 |
|---|---|---|---|
| Следующий трек | `PageDown` | `D-Pad Влево` + `B` | `D-Pad Влево` + `Круг` |
| Предыдущий трек | `PageUp` | `D-Pad Влево` + `X` | `D-Pad Влево` + `Квадрат` |
| Громче (+2 дБ) | `Ctrl + ↑` | `D-Pad Влево` + `RT` | ползунок в окне трея |
| Тише (-2 дБ) | `Ctrl + ↓` | `D-Pad Влево` + `LT` | ползунок в окне трея |
| Открыть/скрыть окно VK | клик по значку в трее (или `key_toggle_window` в `.toml`) | — | — |

При изменении громкости новое значение в дБ на секунду отображается прямо на колесе радио.

### Встроенная антиреклама и расширения
- Галочка **«Антиреклама»** включена по умолчанию: мод одновременно блокирует известные рекламные домены/эндпоинты VK на сетевом уровне WebView2 (`src/adblock.rs`) и отключает аудиорекламу/промо в JS-мосте (`assets/vk_bridge.js`).
- При желании можно подключить любые распакованные расширения Chrome/Edge: нажмите кнопку **«Расширения»** в окне плеера (откроет `%LOCALAPPDATA%\VKRadio\Extensions\`), положите туда папку с `manifest.json` и перезапустите игру.

---

## Безопасность, приватность и проверка чистоты кода

- **Полностью открытый исходный код:** вся логика (`asi/src/` и `assets/vk_bridge.js`) лежит в этом репозитории и свободно проверяется.
- **Прозрачная сборка в GitHub Actions:** официальные бинарники `vk_radio.asi` собираются публичным workflow [`.github/workflows/build-release.yml`](.github/workflows/build-release.yml) на серверах GitHub (`windows-latest`), с прогоном unit-тестов, публикацией `SHA256SUMS.txt` и криптографической аттестацией происхождения **GitHub Artifact Attestations** (Sigstore).
- Проверить подлинность скачанного файла можно одной командой через GitHub CLI:
  ```bash
  gh attestation verify vk_radio.asi --owner Yuskay0
  ```
- **Где хранятся данные входа:** cookies и сессия VK хранятся **только** локально в `%LOCALAPPDATA%\VKRadio\Profile\` внутри стандартного профиля Edge WebView2. Мод никуда не отправляет логины, пароли или токены. Единственные прямые HTTP-запросы из Rust-кода — загрузка картинок обложек треков (`src/art.rs`) по HTTPS, когда включена опция `album_art = true`.

---

## Сборка из исходников

```powershell
git clone https://github.com/Yuskay0/VK-Radio-GTA-VI.git
cd VK-Radio-GTA-VI/asi
cargo test --lib
cargo build --release --target x86_64-pc-windows-msvc
# Готовый плагин: target\x86_64-pc-windows-msvc\release\vk_radio.dll -> переименовать в vk_radio.asi
```

---

## Благодарности и лицензия

Распространяется под лицензией [MIT](LICENSE). Основано на открытых проектах [`c4k3ss/GTA-VI-Spotify-Radio`](https://github.com/c4k3ss/GTA-VI-Spotify-Radio) и [`imkyku/gta-vi-soundcloud-radio`](https://github.com/imkyku/gta-vi-soundcloud-radio) — подробнее см. [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
